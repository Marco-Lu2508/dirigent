//! Turns a `tracing` event into a redacted [`LogEntry`]. Each value is redacted when it is recorded, so the visitor
//! never holds the unredacted text of a stored value.
//!
//! On top of the value patterns, query-string credentials are scrubbed: a `?token=<value>` (and the
//! `access_token`/`refresh_token` spellings) never reaches the ring or the log file with its value. Only a
//! fingerprint may be logged for a token, never the token itself.

use std::collections::BTreeMap;
use std::fmt::Debug;

use dirigent_redact::{REDACTED, SecretSet, redact_field, redact_text};
use dirigent_types::{LogEntry, LogLevel};
use tracing::field::{Field, Visit};

/// Query keys whose values are credentials and must never appear in a log line.
const TOKEN_QUERY_KEYS: &[&str] = &["access_token", "refresh_token", "token"];

/// Replaces the value of every `token=`/`access_token=`/`refresh_token=` query parameter in `text` with
/// [`REDACTED`]. The key stays, so a log line still reads like the URL it came from — minus the secret.
/// A value runs until `&`, whitespace, a quote or an angle bracket.
#[must_use]
pub fn scrub_token_query(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0_usize;
    let mut i = 0_usize;
    while i < bytes.len() {
        let key = TOKEN_QUERY_KEYS.iter().find(|key| {
            bytes[i].is_ascii_alphabetic()
                && lower[i..].starts_with(*key)
                && bytes.get(i + key.len()) == Some(&b'=')
                && key_boundary(bytes.get(i.wrapping_sub(1)))
        });
        let Some(key) = key else {
            i += 1;
            continue;
        };
        let value_start = i + key.len() + 1;
        let value_end = lower[value_start..]
            .find(|c: char| c == '&' || c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .map_or(bytes.len(), |off| value_start + off);
        out.push_str(&text[copied..value_start]);
        out.push_str(REDACTED);
        copied = value_end;
        i = value_end;
    }
    out.push_str(&text[copied..]);
    out
}

/// Whether the byte before a query key can start a parameter (`?`, `&`, whitespace, a quote, or the start).
fn key_boundary(before: Option<&u8>) -> bool {
    match before {
        None => true,
        Some(b) => matches!(b, b'?' | b'&' | b'"' | b'\'' | b'(' | b'=' | b' ') || b.is_ascii_whitespace(),
    }
}

/// Builds the redacted entry for `event`. The message is redacted with `redact_text` against `secrets`; every other
/// field is redacted by its key with `redact_field`.
#[must_use]
pub fn event_to_entry(event: &tracing::Event<'_>, seq: u64, now_ms: i64, secrets: &SecretSet) -> LogEntry {
    let mut visitor = Visitor { secrets, message: String::new(), fields: BTreeMap::new() };
    event.record(&mut visitor);
    let meta = event.metadata();
    LogEntry {
        seq,
        time_ms: now_ms,
        level: level_of(*meta.level()),
        target: meta.target().to_owned(),
        message: visitor.message,
        fields: visitor.fields,
    }
}

/// Maps a `tracing` level onto the log level of the protocol.
fn level_of(level: tracing::Level) -> LogLevel {
    if level == tracing::Level::ERROR {
        LogLevel::Error
    } else if level == tracing::Level::WARN {
        LogLevel::Warn
    } else if level == tracing::Level::INFO {
        LogLevel::Info
    } else if level == tracing::Level::DEBUG {
        LogLevel::Debug
    } else {
        LogLevel::Trace
    }
}

/// Collects the message and the fields of one event, redacting each value on arrival.
struct Visitor<'a> {
    secrets: &'a SecretSet,
    message: String,
    fields: BTreeMap<String, String>,
}

impl Visitor<'_> {
    fn store(&mut self, key: &str, raw: &str) {
        if key == "message" {
            self.message = scrub_token_query(&redact_text(raw, self.secrets));
        } else {
            let redacted = redact_field(key, raw);
            self.fields.insert(key.to_owned(), scrub_token_query(&redacted));
        }
    }
}

impl Visit for Visitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.store(field.name(), value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        // Non-string values (numbers, booleans, `Display` messages) arrive here; the debug text is redacted at once.
        self.store(field.name(), &format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::scrub_token_query;

    #[test]
    fn query_token_value_is_scrubbed_and_neighbours_stay() {
        assert_eq!(
            scrub_token_query("http://127.0.0.1:3080/?token=supersecretvalue&next=/home"),
            "http://127.0.0.1:3080/?token=[redacted]&next=/home"
        );
        assert_eq!(scrub_token_query("pair at ?token=abc123 done"), "pair at ?token=[redacted] done");
        assert_eq!(
            scrub_token_query("?access_token=xyz&refresh_token=zzz"),
            "?access_token=[redacted]&refresh_token=[redacted]"
        );
    }

    #[test]
    fn token_fingerprint_and_plain_text_pass_through() {
        let line = "token fingerprint a1b2c3d4e5f6 recorded";
        assert_eq!(scrub_token_query(line), line);
        assert_eq!(scrub_token_query("no query here"), "no query here");
        // A longer key that merely ends in `token` is not a query parameter of ours.
        assert_eq!(scrub_token_query("mytoken=leave-me"), "mytoken=leave-me");
    }

    #[test]
    fn scrub_is_case_insensitive_and_survives_unicode() {
        assert_eq!(scrub_token_query("?TOKEN=GeheimWert ümlaut"), "?TOKEN=[redacted] ümlaut");
        assert_eq!(scrub_token_query("Grüße ?token=wérte"), "Grüße ?token=[redacted]");
    }
}
