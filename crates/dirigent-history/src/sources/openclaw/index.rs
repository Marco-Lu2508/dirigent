// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! The session index `sessions/sessions.json` of an agent directory (Codeg `SessionMeta`, `openclaw.rs` lines
//! 36-60). It supplies what the record tree does not: the last update time, the model and the origin label. A
//! missing or unreadable index is not an error; the session is read without it.

use std::path::Path;

use serde_json::Value;

use crate::timestamp::value_ms;

/// What the index says about one session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct IndexEntry {
    /// `updatedAt`, milliseconds since the Unix epoch.
    pub(super) updated_at_ms: Option<i64>,
    /// `model`, the model the session was last configured with.
    pub(super) model: Option<String>,
    /// `origin.label`, a name for sessions that have no prompt of their own.
    pub(super) label: Option<String>,
}

/// The index entry whose `sessionId` is `session`, read from `<agent_dir>/sessions/sessions.json`.
#[must_use]
pub(super) fn lookup(agent_dir: &Path, session: &str) -> Option<IndexEntry> {
    let text = std::fs::read_to_string(agent_dir.join("sessions").join("sessions.json")).ok()?;
    let index: Value = serde_json::from_str(&text).ok()?;
    let entries = index.as_object()?;
    entries
        .values()
        .find(|entry| entry.get("sessionId").and_then(Value::as_str) == Some(session))
        .map(parse_entry)
}

/// Reads the fields this source uses from one index entry; anything of the wrong type is ignored.
fn parse_entry(entry: &Value) -> IndexEntry {
    let text = |value: Option<&Value>| {
        value.and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
    };
    IndexEntry {
        updated_at_ms: entry.get("updatedAt").and_then(value_ms),
        model: text(entry.get("model")),
        label: text(entry.get("origin").and_then(|origin| origin.get("label"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_found_by_session_id_and_bad_types_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let json = r#"{
            "k1": {"sessionId": "s-1", "updatedAt": 1772359200000, "model": "m-a", "origin": {"label": "L"}},
            "k2": {"sessionId": "s-2", "updatedAt": "soon", "model": 7}
        }"#;
        std::fs::write(sessions.join("sessions.json"), json).unwrap();
        let first = lookup(dir.path(), "s-1").unwrap();
        assert_eq!(first.updated_at_ms, Some(1_772_359_200_000));
        assert_eq!(first.model.as_deref(), Some("m-a"));
        assert_eq!(first.label.as_deref(), Some("L"));
        let second = lookup(dir.path(), "s-2").unwrap();
        assert_eq!(second, IndexEntry::default());
        assert!(lookup(dir.path(), "missing").is_none());
    }

    #[test]
    fn a_missing_index_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(lookup(dir.path(), "s-1").is_none());
    }
}
