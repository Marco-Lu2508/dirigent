//! Shared helpers of the history tests: the generated fixtures, a writable copy of the store and the normal form
//! used to compare the remote mapping with the local `state.db` reader.

use std::path::{Path, PathBuf};

use dirigent_hermes::gateway::StoredTranscriptRow;
use dirigent_types::{ToolContent, TranscriptItem};
use serde_json::Value;

/// The fixture directory made by `scripts/hermes-fixtures/generate.py`.
pub fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/history")
}

/// The entries of `sessions.json`.
pub fn listing() -> Vec<Value> {
    serde_json::from_slice::<Value>(&std::fs::read(fixtures().join("sessions.json")).expect("sessions.json"))
        .expect("json")
        .as_array()
        .expect("array")
        .clone()
}

/// The raw projection rows Hermes produced for a session.
pub fn expected_json(id: &str) -> Vec<Value> {
    let path = fixtures().join(format!("expected/{id}.json"));
    serde_json::from_slice::<Value>(&std::fs::read(path).expect("expected rows"))
        .expect("json")
        .as_array()
        .expect("array")
        .clone()
}

/// The projection rows as the client decodes them.
pub fn expected_rows(id: &str) -> Vec<StoredTranscriptRow> {
    expected_json(id)
        .into_iter()
        .map(|row| serde_json::from_value(row).expect("a gateway row decodes"))
        .collect()
}

/// A writable Hermes home with a copy of the fixture store (journal mode WAL, as Hermes keeps it).
pub fn home_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::copy(fixtures().join("state.db"), dir.path().join("state.db")).expect("copy store");
    dir
}

pub fn db(home: &Path) -> PathBuf {
    home.join("state.db")
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The items of a transcript in a form that both mappings can agree on: no turn ends (the gateway rows carry no
/// finish reason), no tool output text (the gateway projection keeps it for edit tools only) and white space
/// collapsed (Hermes joins content parts with one newline, the local reader with a blank line).
pub fn normal(items: &[TranscriptItem]) -> Vec<Value> {
    items
        .iter()
        .filter(|item| !matches!(item, TranscriptItem::TurnEnded { .. }))
        .map(|item| {
            let mut item = item.clone();
            match &mut item {
                TranscriptItem::UserMessage { text, .. }
                | TranscriptItem::AgentMessage { text, .. }
                | TranscriptItem::Thought { text, .. }
                | TranscriptItem::Notice { text, .. } => *text = squash(text),
                TranscriptItem::ToolCall(call) => {
                    call.content.retain(|content| matches!(content, ToolContent::Diff { .. }));
                }
                _ => {}
            }
            serde_json::to_value(&item).expect("item json")
        })
        .collect()
}
