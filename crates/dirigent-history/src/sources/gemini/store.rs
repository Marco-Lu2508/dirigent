// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Reads a Gemini CLI chat file into its metadata and message list. A `.json` file is one object. A `.jsonl` file
//! is replayed record by record the way gemini-cli's `loadConversationRecord` does (Codeg `parse_jsonl_chat_value`,
//! `src-tauri/src/parsers/gemini.rs`, lines 248-424): `$rewindTo` truncates after a message, a record with an `id`
//! replaces that message in place, `$set` merges metadata (and a `messages` array clears and rebuilds the list), and
//! a partial metadata record (`sessionId` and `projectHash`) merges its inline messages.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Map, Value};

use crate::error::HistoryError;
use crate::jsonl;

/// A chat file read into its metadata (without `messages`) and its replayed message list.
#[derive(Debug, Default)]
pub(super) struct Chat {
    pub(super) metadata: Map<String, Value>,
    pub(super) messages: Vec<Value>,
    /// Lines that could not be read, or the whole file when it is not a JSON object.
    pub(super) skipped: u32,
}

/// Reads a chat file. `.jsonl` files are replayed; anything else is parsed as one JSON object.
pub(super) fn read(path: &Path) -> Result<Chat, HistoryError> {
    let is_jsonl = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jsonl"));
    if is_jsonl { read_jsonl(path) } else { read_json(path) }
}

fn read_json(path: &Path) -> Result<Chat, HistoryError> {
    let raw = std::fs::read_to_string(path).map_err(|err| HistoryError::io(path, err))?;
    Ok(match serde_json::from_str::<Value>(&raw) {
        Ok(Value::Object(mut object)) => {
            let messages = match object.remove("messages") {
                Some(Value::Array(list)) => list,
                _ => Vec::new(),
            };
            Chat { metadata: object, messages, skipped: 0 }
        }
        _ => Chat { skipped: 1, ..Chat::default() },
    })
}

fn read_jsonl(path: &Path) -> Result<Chat, HistoryError> {
    let mut replay = Replay::default();
    let stats = jsonl::read_file(path, |record| replay.record(&record))?;
    Ok(Chat { metadata: replay.metadata, messages: replay.messages, skipped: stats.skipped })
}

/// The state of a replay: metadata, the message list, and where each message id sits in the list.
#[derive(Default)]
struct Replay {
    metadata: Map<String, Value>,
    messages: Vec<Value>,
    index_by_id: HashMap<String, usize>,
}

impl Replay {
    /// Replaces the message with this id in place, or appends it. Whole-record replacement, like gemini's JS `Map`.
    fn upsert(&mut self, id: &str, value: Value) {
        if let Some(index) = self.index_by_id.get(id).copied() {
            self.messages[index] = value;
        } else {
            self.index_by_id.insert(id.to_owned(), self.messages.len());
            self.messages.push(value);
        }
    }

    /// Drops the message with this id and everything after it. An unknown id clears the whole history.
    fn rewind(&mut self, id: &str) {
        if let Some(index) = self.index_by_id.get(id).copied() {
            self.messages.truncate(index);
            self.index_by_id.retain(|_, position| *position < index);
        } else {
            self.messages.clear();
            self.index_by_id.clear();
        }
    }

    fn absorb(&mut self, list: &[Value]) {
        for message in list {
            if let Some(id) = message.get("id").and_then(Value::as_str) {
                let id = id.to_owned();
                self.upsert(&id, message.clone());
            }
        }
    }

    fn merge_metadata(&mut self, object: &Map<String, Value>) {
        for (key, value) in object {
            if key != "messages" {
                self.metadata.insert(key.clone(), value.clone());
            }
        }
    }

    /// Classifies one record in gemini's order: rewind, message, `$set`, then partial metadata.
    fn record(&mut self, value: &Value) {
        let Some(object) = value.as_object() else { return };
        if let Some(id) = object.get("$rewindTo").and_then(Value::as_str) {
            let id = id.to_owned();
            self.rewind(&id);
            return;
        }
        if let Some(id) = object.get("id").and_then(Value::as_str) {
            let id = id.to_owned();
            self.upsert(&id, value.clone());
            return;
        }
        if let Some(set) = object.get("$set").and_then(Value::as_object) {
            if let Some(list) = set.get("messages").and_then(Value::as_array) {
                self.messages.clear();
                self.index_by_id.clear();
                self.absorb(list);
            }
            self.merge_metadata(set);
            return;
        }
        let partial = object.get("sessionId").and_then(Value::as_str).is_some()
            && object.get("projectHash").and_then(Value::as_str).is_some();
        if partial {
            self.merge_metadata(object);
            if let Some(list) = object.get("messages").and_then(Value::as_array) {
                self.absorb(list);
            }
        }
    }
}

/// Whether `path` is a chat file: `chats/session-*.json(l)` or a sub-agent transcript `chats/<parent>/<id>.json(l)`.
pub(super) fn is_chat_file(path: &Path) -> bool {
    let Some(extension) = path.extension().and_then(|e| e.to_str()) else { return false };
    if !matches!(extension.to_ascii_lowercase().as_str(), "json" | "jsonl") {
        return false;
    }
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let parent = path.parent().and_then(Path::file_name).and_then(|n| n.to_str());
    if parent == Some("chats") {
        return file_name.starts_with("session-");
    }
    path.parent().and_then(Path::parent).and_then(Path::file_name).and_then(|n| n.to_str()) == Some("chats")
}
