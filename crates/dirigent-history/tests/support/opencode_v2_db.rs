//! Synthetic `OpenCode` databases in other shapes: the 2.x store (`session_v2`, `session_message`,
//! `session_part`) and one session of hand-written raw rows for the edge and prefix tests. Every value is invented.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{Value, json};

use super::opencode_db::session;

/// The only session of [`build_v2`].
pub const V2_ROOT: &str = "ses_v2";
/// The only session of [`build_raw`].
pub const RAW: &str = "ses_raw";

/// Creates the 1.x tables.
fn legacy_tables(conn: &Connection) {
    conn.execute_batch(
        "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, title TEXT,
            time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
         CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL,
            time_created INTEGER NOT NULL, data TEXT NOT NULL);
         CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT NOT NULL,
            time_created INTEGER NOT NULL, data TEXT NOT NULL);",
    )
    .unwrap();
}

/// A database with one session of raw rows: `messages` are message `data` strings (message `i` is `m{i}`, created
/// at `1000 + i`), `parts` are `(message index, data string)` pairs. Nothing is validated, so rows may be damaged.
pub fn build_raw(dir: &Path, messages: &[&str], parts: &[(usize, &str)]) -> PathBuf {
    let path = dir.join("opencode.db");
    let conn = Connection::open(&path).unwrap();
    legacy_tables(&conn);
    session(&conn, RAW, None, Some("Raw"), 1000, 2000);
    for (index, data) in messages.iter().enumerate() {
        let created = 1000 + i64::try_from(index).unwrap();
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, data) VALUES (?1, ?2, ?3, ?4)",
            (format!("m{index}"), RAW, created, data),
        )
        .unwrap();
    }
    for (index, (owner, data)) in parts.iter().enumerate() {
        let created = 5000 + i64::try_from(index).unwrap();
        conn.execute(
            "INSERT INTO part (id, message_id, time_created, data) VALUES (?1, ?2, ?3, ?4)",
            (format!("p{index:03}"), format!("m{owner}"), created, data),
        )
        .unwrap();
    }
    path
}

/// A 2.x database: no 1.x tables. The session has a user prompt with a file, an assistant message with inline
/// content (reasoning, text, an edit tool) whose first text part lives in `session_part`, a compaction, a user
/// shell command, a `synthetic` notice (not a conversation message) and a second assistant message with tokens.
pub fn build_v2(dir: &Path) -> PathBuf {
    let path = dir.join("opencode.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT NOT NULL,
            title TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
         CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL, type TEXT NOT NULL,
            seq INTEGER NOT NULL, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL);
         CREATE TABLE session_part (message_id TEXT NOT NULL, session_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
            type TEXT NOT NULL, call_id TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL,
            data TEXT NOT NULL, PRIMARY KEY (message_id, ordinal));",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO session_v2 (id, parent_id, directory, title, time_created, time_updated)
         VALUES (?1, NULL, '/work/app', NULL, 100, 900)",
        [V2_ROOT],
    )
    .unwrap();
    let rows: [(&str, &str, Value); 6] = [
        (
            "v1",
            "user",
            json!({"text": "Add a flag", "files": [{"name": "cli.rs"}, {"name": "skip.rs", "mention": {}}]}),
        ),
        (
            "v2",
            "assistant",
            v2_assistant(
                &json!({"input": 40, "output": 8, "reasoning": 5, "cache": {"read": 2, "write": 1}}),
            ),
        ),
        ("v3", "compaction", json!({"status": "completed", "reason": "auto"})),
        (
            "v4",
            "shell",
            json!({"shellID": "sh1", "command": "ls", "status": "exited", "exit": 0, "output": {"output": "a.txt"}}),
        ),
        ("v5", "synthetic", json!({"text": "notice to the model"})),
        (
            "v6",
            "assistant",
            json!({"model": {"id": "model-z"}, "tokens": {"input": 10, "output": 2}, "content": [{"type": "text", "text": "Done."}]}),
        ),
    ];
    for (seq, (id, kind, data)) in rows.iter().enumerate() {
        let seq = i64::try_from(seq).unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq, time_created, time_updated, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            (id, V2_ROOT, kind, seq, 200 + seq * 100, data.to_string()),
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
         VALUES ('v2', ?1, 0, 'text', NULL, 0, 0, ?2)",
        (V2_ROOT, json!({"text": "Adding it."}).to_string()),
    )
    .unwrap();
    path
}

fn v2_assistant(tokens: &Value) -> Value {
    json!({
        "model": {"id": "model-y", "providerID": "example"},
        "tokens": tokens,
        "content": [
            {"type": "reasoning", "text": "Where is the parser?"},
            {"type": "tool", "id": "t1", "name": "edit", "state": {
                "status": "completed",
                "input": {"path": "/work/app/cli.rs", "old_string": "x", "new_string": "y"},
                "output": "ok"}}
        ]
    })
}
