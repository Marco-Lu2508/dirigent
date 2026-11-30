//! Synthetic `OpenCode` databases for the H15 tests, built at test time with `OpenCode`'s table names and JSON
//! `data` columns. Every value is invented; nothing is copied from a real session.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{Value, json};

/// A session with a user prompt, two assistant turns, tools (one failing), a compaction and two models.
pub const ROOT: &str = "ses_root";
/// A sub-agent session whose `parent_id` is [`ROOT`].
pub const CHILD: &str = "ses_child";
/// A session with no messages.
pub const EMPTY: &str = "ses_empty";

/// Writes a database at `dir/opencode.db` and returns its path. With `with_parts` false, the `part` table is
/// left out, as in an older store.
pub fn build(dir: &Path, with_parts: bool) -> PathBuf {
    let path = dir.join("opencode.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE session (id TEXT PRIMARY KEY, directory TEXT, parent_id TEXT, title TEXT,
            time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL);
         CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL,
            time_created INTEGER NOT NULL, data TEXT NOT NULL);",
    )
    .unwrap();
    if with_parts {
        conn.execute_batch(
            "CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT NOT NULL,
                time_created INTEGER NOT NULL, data TEXT NOT NULL);",
        )
        .unwrap();
    }
    session(&conn, ROOT, None, None, 1000, 9000);
    session(&conn, CHILD, Some(ROOT), Some("Sub task"), 5000, 6000);
    session(&conn, EMPTY, None, None, 100, 100);

    message(&conn, "m1", ROOT, 1000, &json!({"role": "user"}));
    message(&conn, "m2", ROOT, 2000, &assistant("model-a", 100, 20, 7, 10, 3));
    message(&conn, "m3", ROOT, 3000, &assistant("model-b", 50, 10, 0, 0, 0));
    message(&conn, "m4", CHILD, 5000, &json!({"role": "user"}));
    message(&conn, "m5", CHILD, 5100, &assistant("model-a", 30, 5, 0, 0, 0));
    if with_parts {
        part(&conn, "p1", "m1", 1001, &json!({"type": "text", "text": "Fix the parser"}));
        part(
            &conn,
            "p1b",
            "m1",
            1002,
            &json!({"type": "file", "filename": "main.rs", "source": {"path": "src/main.rs"}}),
        );
        part(&conn, "p2", "m2", 2001, &json!({"type": "reasoning", "text": "Need to read the file."}));
        part(&conn, "p3", "m2", 2002, &json!({"type": "text", "text": "Reading it now."}));
        part(&conn, "p4", "m2", 2003, &read_tool());
        part(&conn, "p5", "m2", 2004, &edit_tool());
        part(&conn, "p6", "m2", 2005, &failing_bash_tool());
        part(&conn, "p7", "m2", 2006, &json!({"type": "compaction", "auto": true}));
        part(
            &conn,
            "p6b",
            "m2",
            2007,
            &json!({"type": "patch", "hash": "abc", "files": ["/home/dev/demo/src/lib.rs"]}),
        );
        part(&conn, "p8", "m3", 3001, &json!({"type": "text", "text": "All fixed."}));
        part(&conn, "p8b", "m3", 3002, &json!({"type": "file", "filename": "notes.md"}));
        part(&conn, "p9", "m4", 5001, &json!({"type": "text", "text": "Look at tests"}));
        part(&conn, "p10", "m5", 5101, &json!({"type": "text", "text": "Done."}));
    }
    path
}

pub fn session(
    conn: &Connection,
    id: &str,
    parent: Option<&str>,
    title: Option<&str>,
    created: i64,
    updated: i64,
) {
    conn.execute(
        "INSERT INTO session (id, directory, parent_id, title, time_created, time_updated)
         VALUES (?1, '/home/dev/demo', ?2, ?3, ?4, ?5)",
        (id, parent, title, created, updated),
    )
    .unwrap();
}

pub fn message(conn: &Connection, id: &str, session: &str, created: i64, data: &Value) {
    conn.execute(
        "INSERT INTO message (id, session_id, time_created, data) VALUES (?1, ?2, ?3, ?4)",
        (id, session, created, data.to_string()),
    )
    .unwrap();
}

pub fn part(conn: &Connection, id: &str, message: &str, created: i64, data: &Value) {
    conn.execute(
        "INSERT INTO part (id, message_id, time_created, data) VALUES (?1, ?2, ?3, ?4)",
        (id, message, created, data.to_string()),
    )
    .unwrap();
}

/// An assistant message with its model and token counts.
pub fn assistant(
    model: &str,
    input: u64,
    output: u64,
    reasoning: u64,
    cache_read: u64,
    cache_write: u64,
) -> Value {
    json!({
        "role": "assistant",
        "modelID": model,
        "providerID": "example",
        "tokens": {
            "input": input,
            "output": output,
            "reasoning": reasoning,
            "cache": {"read": cache_read, "write": cache_write}
        }
    })
}

fn read_tool() -> Value {
    json!({
        "type": "tool", "callID": "c1", "tool": "read",
        "state": {
            "status": "completed",
            "input": {"filePath": "/home/dev/demo/src/lib.rs"},
            "output": "fn main() {}",
            "title": "read src/lib.rs"
        }
    })
}

fn edit_tool() -> Value {
    json!({
        "type": "tool", "callID": "c2", "tool": "edit",
        "state": {
            "status": "completed",
            "input": {"filePath": "/home/dev/demo/src/lib.rs", "oldString": "fn a() {}", "newString": "fn b() {}"},
            "output": "Edit applied."
        }
    })
}

fn failing_bash_tool() -> Value {
    json!({
        "type": "tool", "callID": "c3", "tool": "bash",
        "state": {"status": "error", "input": {"command": "cargo test"}, "error": "exit 101"}
    })
}
