//! Log filter: level, text (plain or `/regex/`) and the query string of `LOG_QUERY`. Pure: no Leptos, no web-sys.
//!
//! The server matches plain text only, so plain text is sent as `q`. A `/regex/` is applied in the browser to the
//! entries that are loaded and to live entries; it is never sent. An invalid regex is not sent and matches nothing.

use std::fmt::Write as _;

use dirigent_types::{LogEntry, LogLevel};
use regex::{Regex, RegexBuilder};

/// Longest accepted text filter, in characters.
pub const MAX_PATTERN_CHARS: usize = 200;

/// Compiled-regex size cap, in bytes.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// Level names in menu order, most severe first.
pub const LEVEL_OPTIONS: [LogLevel; 5] =
    [LogLevel::Error, LogLevel::Warn, LogLevel::Info, LogLevel::Debug, LogLevel::Trace];

/// The wire name of a level, as the server expects it in `level=`.
#[must_use]
pub fn level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "error",
        LogLevel::Warn => "warn",
        LogLevel::Info => "info",
        LogLevel::Debug => "debug",
        LogLevel::Trace => "trace",
    }
}

/// The level of a select value; `""` means all levels.
#[must_use]
pub fn level_from_name(name: &str) -> Option<LogLevel> {
    LEVEL_OPTIONS.into_iter().find(|level| level_name(*level) == name)
}

/// How the text box is read.
#[derive(Debug, Clone)]
pub enum TextMatch {
    /// No text: matches everything.
    Empty,
    /// Plain text, lowercased: a case-insensitive substring. Sent to the server as `q`.
    Literal(String),
    /// A `/regex/` (case-insensitive). Applied in the browser only.
    Regex(Regex),
    /// Too long, or a regex that does not compile. Matches nothing and is not sent. Holds the reason.
    Invalid(String),
}

/// The text box value with its parsed reading. Equality compares the source text only.
#[derive(Debug, Clone)]
pub struct Matcher {
    source: String,
    kind: TextMatch,
}

impl Matcher {
    /// Parses the text box value.
    #[must_use]
    pub fn new(source: &str) -> Self {
        Self { source: source.to_owned(), kind: parse_text(source) }
    }

    /// The text as typed.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The parsed reading.
    #[must_use]
    pub fn kind(&self) -> &TextMatch {
        &self.kind
    }
}

impl PartialEq for Matcher {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for Matcher {}

/// Reads the text box: `""` is empty, `/.../` is a regex, anything else is plain text.
#[must_use]
pub fn parse_text(input: &str) -> TextMatch {
    if input.is_empty() {
        return TextMatch::Empty;
    }
    if input.chars().count() > MAX_PATTERN_CHARS {
        return TextMatch::Invalid(format!("longer than {MAX_PATTERN_CHARS} characters"));
    }
    if input.len() >= 2 && input.starts_with('/') && input.ends_with('/') {
        // Both ends are the one-byte ASCII slash, so the slice bounds sit on character boundaries.
        let pattern = &input[1..input.len() - 1];
        return match RegexBuilder::new(pattern).case_insensitive(true).size_limit(REGEX_SIZE_LIMIT).build() {
            Ok(regex) => TextMatch::Regex(regex),
            Err(err) => TextMatch::Invalid(err.to_string()),
        };
    }
    TextMatch::Literal(input.to_lowercase())
}

/// The level and text filter of the viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Only entries at this level or more severe; `None` means all levels.
    pub level: Option<LogLevel>,
    /// The parsed text box.
    pub matcher: Matcher,
}

impl Default for Filter {
    fn default() -> Self {
        Self { level: None, matcher: Matcher::new("") }
    }
}

impl Filter {
    /// Builds the filter from the select and the text box values.
    #[must_use]
    pub fn new(level: Option<LogLevel>, text: &str) -> Self {
        Self { level, matcher: Matcher::new(text) }
    }

    /// Whether `entry` passes both the level and the text filter. Used for loaded and for live entries.
    #[must_use]
    pub fn matches(&self, entry: &LogEntry) -> bool {
        level_matches(self.level, entry.level) && self.text_matches(entry)
    }

    fn text_matches(&self, entry: &LogEntry) -> bool {
        match self.matcher.kind() {
            TextMatch::Empty => true,
            TextMatch::Literal(needle) => {
                entry.message.to_lowercase().contains(needle)
                    || entry.fields.values().any(|value| value.to_lowercase().contains(needle))
            }
            TextMatch::Regex(regex) => {
                regex.is_match(&entry.message) || entry.fields.values().any(|value| regex.is_match(value))
            }
            TextMatch::Invalid(_) => false,
        }
    }
}

/// Whether an entry at `level` passes the filter level `max`: the same level or more severe.
#[must_use]
pub fn level_matches(max: Option<LogLevel>, level: LogLevel) -> bool {
    max.is_none_or(|max| level <= max)
}

/// The query string of `LOG_QUERY`, in the order `level`, `q`, `since`, `limit`. Empty parts are left out.
///
/// Returns `None` when the text box is invalid: nothing is sent. A regex is not sent as `q`; the browser applies it.
#[must_use]
pub fn query_string(filter: &Filter, since: Option<u64>, limit: u32) -> Option<String> {
    let mut parts = Vec::with_capacity(4);
    if let Some(level) = filter.level {
        parts.push(format!("level={}", level_name(level)));
    }
    match filter.matcher.kind() {
        TextMatch::Invalid(_) => return None,
        TextMatch::Literal(_) => parts.push(format!("q={}", encode(filter.matcher.source()))),
        TextMatch::Empty | TextMatch::Regex(_) => {}
    }
    if let Some(since) = since {
        parts.push(format!("since={since}"));
    }
    parts.push(format!("limit={limit}"));
    Some(parts.join("&"))
}

/// Percent-encodes a query value: unreserved characters stay, every other byte becomes `%XX`.
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}
