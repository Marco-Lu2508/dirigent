// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Codex file names and the session index. Codeg's `RolloutFileName` (`src-tauri/src/parsers/codex.rs`, lines
//! 58-98) and `load_thread_name_index` (633-665), reduced to what the source needs.

use std::collections::HashMap;
use std::io::BufRead;
use std::path::Path;

use serde_json::Value;

use crate::text::{TITLE_MAX_CHARS, truncate_chars};

/// `YYYY-MM-DDTHH-MM-SS`, the timestamp part of a rollout name.
const TIMESTAMP_LEN: usize = 19;

/// What a rollout file name says: the thread it belongs to and when it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RolloutName {
    /// The fixed-width timestamp; lexicographic order is chronological order.
    pub(super) timestamp: String,
    /// The thread id (the session id in Dirigent's terms).
    pub(super) thread: String,
}

/// Parses `rollout-<ts>-<thread>.jsonl` and `rollout-<ts>-<thread>_<rollout>.jsonl` (a reverted thread).
/// `None` for any other name.
pub(super) fn parse_rollout_name(path: &Path) -> Option<RolloutName> {
    let stem = path.file_name()?.to_str()?.strip_suffix(".jsonl")?;
    let rest = stem.strip_prefix("rollout-")?;
    let timestamp = rest.get(..TIMESTAMP_LEN)?;
    if !looks_like_timestamp(timestamp) {
        return None;
    }
    let thread = rest.get(TIMESTAMP_LEN..)?.strip_prefix('-')?.split('_').next()?;
    (!thread.is_empty()).then(|| RolloutName { timestamp: timestamp.to_owned(), thread: thread.to_owned() })
}

/// The shape `2026-03-01T10-00-00`: digits with `-` and `T` separators.
fn looks_like_timestamp(text: &str) -> bool {
    text.bytes().enumerate().all(|(at, byte)| match at {
        4 | 7 | 13 | 16 => byte == b'-',
        10 => byte == b'T',
        _ => byte.is_ascii_digit(),
    })
}

/// A thread name as Dirigent shows it: white space collapsed, at most 100 characters. `None` when blank.
pub(super) fn usable_name(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then(|| truncate_chars(&collapsed, TITLE_MAX_CHARS))
}

/// Reads `session_index.jsonl`: thread id to the name the user gave it. Blank names are ignored, a later line for
/// the same thread wins, and a missing or unreadable file gives an empty map.
pub(super) fn read_index(path: &Path) -> HashMap<String, String> {
    let mut names = HashMap::new();
    let Ok(file) = std::fs::File::open(path) else { return names };
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(value) = serde_json::from_str::<Value>(&line) else { continue };
        let id = value.get("id").and_then(Value::as_str);
        let name = value.get("thread_name").and_then(Value::as_str).and_then(usable_name);
        if let (Some(id), Some(name)) = (id, name) {
            names.insert(id.to_owned(), name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_split_into_timestamp_and_thread() {
        let plain = Path::new("rollout-2026-03-01T10-00-00-0b9a1c2e-c0de-4a5b-8c9d-000000000001.jsonl");
        let parsed = parse_rollout_name(plain).unwrap();
        assert_eq!(parsed.timestamp, "2026-03-01T10-00-00");
        assert_eq!(parsed.thread, "0b9a1c2e-c0de-4a5b-8c9d-000000000001");
        let reverted = Path::new("rollout-2026-03-02T09-30-00-0b9a1c2e-c0de-4a5b-8c9d-000000000002_r2.jsonl");
        assert_eq!(parse_rollout_name(reverted).unwrap().thread, "0b9a1c2e-c0de-4a5b-8c9d-000000000002");
        assert!(parse_rollout_name(Path::new("notes.jsonl")).is_none());
        assert!(parse_rollout_name(Path::new("rollout-2026-03-01X10-00-00-abc.jsonl")).is_none());
        assert!(parse_rollout_name(Path::new("rollout-2026-03-01T10-00-00-.jsonl")).is_none());
    }

    #[test]
    fn blank_names_are_not_usable() {
        assert_eq!(usable_name("  \t "), None);
        assert_eq!(usable_name(" Fix   the\nparser "), Some("Fix the parser".to_owned()));
    }
}
