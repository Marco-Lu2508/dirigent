// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! `OpenCode` 2's newer store: `session_v2` and `session_message` rows (and, from 2.2.5, `session_part` rows).
//! Ported from Codeg's `load_v2_messages` and its helpers (`src-tauri/src/parsers/opencode.rs`, lines 861-1058,
//! 2716-2830, 2898-2975). The rows are rewritten into the 1.x shape (`role`, `modelID`, `tokens`, one part per
//! content block) so one fold reads both stores.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::error::HistoryError;
use crate::sqlite::columns;

/// Messages as the fold reads them (`id`, creation time, JSON) and their parts by message id.
pub(super) type Rows = (Vec<(String, i64, Value)>, HashMap<String, Vec<Value>>);

/// Whether the database has the tables the newer store is read from.
pub(super) fn present(conn: &Connection) -> bool {
    columns(conn, "session_v2").is_some() && columns(conn, "session_message").is_some()
}

/// The newer store's rows of one session, in the shape the fold reads. Rows that are not JSON count as skipped;
/// `synthetic` rows (notices to the model) are not part of the conversation.
pub(super) fn load_rows(
    conn: &Connection,
    db: &Path,
    id: &str,
    skipped: &mut u32,
) -> Result<Rows, HistoryError> {
    let mut statement = conn
        .prepare(
            "SELECT id, type, time_created, data FROM session_message WHERE session_id = ?1 \
             AND type IN ('user', 'assistant', 'compaction', 'shell') ORDER BY seq ASC",
        )
        .map_err(|err| super::read::sql_error(db, &err))?;
    let rows = statement
        .query_map([id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(|err| super::read::sql_error(db, &err))?;
    let mut stored = Vec::new();
    for row in rows {
        let (message_id, kind, created, data) = row.map_err(|err| super::read::sql_error(db, &err))?;
        match serde_json::from_str::<Value>(&data) {
            Ok(value) => stored.push((message_id, kind, created, value)),
            Err(_) => *skipped = skipped.saturating_add(1),
        }
    }
    let mut row_parts = part_rows(conn, id);
    let mut messages = Vec::new();
    let mut parts: HashMap<String, Vec<Value>> = HashMap::new();
    for (message_id, kind, created, value) in stored {
        let time =
            value.get("time").and_then(|t| t.get("created")).and_then(Value::as_i64).unwrap_or(created);
        let (data, message_parts) = match kind.as_str() {
            "user" => (json!({"role": "user"}), user_parts(&value)),
            "assistant" => {
                // Rows in `session_part` come before any inline content (Codeg's `splice_v2_parts`).
                let mut content = row_parts.remove(&message_id).unwrap_or_default();
                content.extend(value.get("content").and_then(Value::as_array).cloned().unwrap_or_default());
                (assistant_data(&value), content.iter().filter_map(assistant_part).collect())
            }
            "compaction" => match value.get("status").and_then(Value::as_str) {
                Some("completed") => (json!({"role": "assistant"}), vec![json!({"type": "compaction"})]),
                _ => continue,
            },
            "shell" => match shell_part(&message_id, &value) {
                Some(part) => (json!({"role": "assistant"}), vec![part]),
                None => continue,
            },
            _ => continue,
        };
        parts.insert(message_id.clone(), message_parts);
        messages.push((message_id, time, data));
    }
    Ok((messages, parts))
}

/// The `session_part` rows of the session's assistant messages in `ordinal` order; a database from before 2.2.5
/// has no such table, so there are none. The row's `type` column only fills a part that lacks one.
fn part_rows(conn: &Connection, session: &str) -> HashMap<String, Vec<Value>> {
    let mut out: HashMap<String, Vec<Value>> = HashMap::new();
    let Some(cols) = columns(conn, "session_part") else { return out };
    if ["message_id", "session_id", "ordinal", "type", "data"].iter().any(|c| !cols.contains(*c)) {
        return out;
    }
    let Ok(mut statement) = conn.prepare(
        "SELECT message_id, type, data FROM session_part WHERE session_id = ?1 ORDER BY message_id, ordinal",
    ) else {
        return out;
    };
    let Ok(rows) = statement.query_map([session], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
    }) else {
        return out;
    };
    for (message_id, kind, data) in rows.flatten() {
        let Ok(mut part) = serde_json::from_str::<Value>(&data) else { continue };
        if let Some(fields) = part.as_object_mut() {
            fields.entry("type").or_insert(Value::String(kind));
        }
        out.entry(message_id).or_default().push(part);
    }
    out
}

/// The message-level fields of an assistant row, under their 1.x names.
fn assistant_data(value: &Value) -> Value {
    let mut data = json!({"role": "assistant"});
    if let (Some(fields), Some(model)) = (data.as_object_mut(), value.get("model").and_then(|m| m.get("id")))
    {
        fields.insert("modelID".to_owned(), model.clone());
    }
    for key in ["tokens", "error"] {
        if let (Some(fields), Some(found)) = (data.as_object_mut(), value.get(key)) {
            fields.insert(key.to_owned(), found.clone());
        }
    }
    data
}

/// A user row's `text` and its attachments (`files`, which a `mention` already names in the text).
fn user_parts(value: &Value) -> Vec<Value> {
    let mut parts = Vec::new();
    if let Some(text) = value.get("text").and_then(Value::as_str) {
        parts.push(json!({"type": "text", "text": text}));
    }
    for file in value.get("files").and_then(Value::as_array).into_iter().flatten() {
        if file.get("mention").is_some() {
            continue;
        }
        let name = file
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| file.get("source").and_then(|s| s.get("uri")).and_then(Value::as_str));
        if let Some(name) = name {
            parts.push(json!({"type": "file", "filename": name}));
        }
    }
    parts
}

/// One content block of an assistant row as a 1.x part: a `tool` block names its call `id` and `name`.
fn assistant_part(part: &Value) -> Option<Value> {
    match part.get("type").and_then(Value::as_str)? {
        "text" | "reasoning" => Some(part.clone()),
        "tool" => Some(json!({
            "type": "tool",
            "callID": part.get("id")?,
            "tool": part.get("name").and_then(Value::as_str).unwrap_or("unknown"),
            "state": part.get("state").cloned().unwrap_or(Value::Null),
        })),
        _ => None,
    }
}

/// A command the user ran themselves, as a `bash` tool part.
fn shell_part(id: &str, shell: &Value) -> Option<Value> {
    let command = shell.get("command").and_then(Value::as_str)?;
    let call = shell.get("shellID").and_then(Value::as_str).unwrap_or(id);
    let status = shell.get("status").and_then(Value::as_str).unwrap_or_default();
    let output =
        shell.get("output").and_then(|o| o.get("output")).and_then(Value::as_str).unwrap_or_default();
    let state = match status {
        "timeout" | "killed" => json!({"status": "error", "input": {"command": command}, "error": status}),
        "running" => json!({"status": "running", "input": {"command": command}}),
        _ => json!({"status": "completed", "input": {"command": command}, "output": output}),
    };
    Some(json!({"type": "tool", "callID": call, "tool": "bash", "state": state}))
}
