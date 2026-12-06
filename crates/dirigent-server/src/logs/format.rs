//! Turns a `tracing` event into a redacted [`LogEntry`]. Each value is redacted when it is recorded, so the visitor
//! never holds the unredacted text of a stored value.

use std::collections::BTreeMap;
use std::fmt::Debug;

use dirigent_redact::{SecretSet, redact_field, redact_text};
use dirigent_types::{LogEntry, LogLevel};
use tracing::field::{Field, Visit};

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
            self.message = redact_text(raw, self.secrets).into_owned();
        } else {
            self.fields.insert(key.to_owned(), redact_field(key, raw).into_owned());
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
