//! Builds synthetic Antigravity stores for the tests: a protobuf encoder for the `gemini_coder.Step` subset the
//! source reads, and SQLite databases with the `steps`, `gen_metadata` and `conversation_summaries` tables.
//! Every value is invented here; no real conversation is copied.

#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use rusqlite::Connection;

/// Appends a base-128 varint.
pub fn varint(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Appends a length-delimited field.
pub fn bytes_field(field: u32, data: &[u8], out: &mut Vec<u8>) {
    varint(u64::from(field) << 3 | 2, out);
    varint(data.len() as u64, out);
    out.extend_from_slice(data);
}

/// Appends a string field.
pub fn str_field(field: u32, text: &str, out: &mut Vec<u8>) {
    bytes_field(field, text.as_bytes(), out);
}

/// Appends a varint field.
pub fn int_field(field: u32, value: u64, out: &mut Vec<u8>) {
    varint(u64::from(field) << 3, out);
    varint(value, out);
}

/// Encodes a message from its already-encoded fields.
pub fn message(build: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    build(&mut out);
    out
}

/// A `metadata` message with `created_at` set to `seconds` and an optional tool call `(id, name, args)`.
pub fn metadata(seconds: u64, tool: Option<(&str, &str, &str)>) -> Vec<u8> {
    message(|out| {
        let stamp = message(|stamp| int_field(1, seconds, stamp));
        bytes_field(1, &stamp, out);
        if let Some((id, name, args)) = tool {
            let call = message(|call| {
                str_field(1, id, call);
                str_field(2, name, call);
                str_field(3, args, call);
            });
            bytes_field(4, &call, out);
        }
    })
}

/// A user prompt: `Step.user_input` (field 19) with `query` (field 1).
pub fn user_step(text: &str) -> Vec<u8> {
    message(|step| {
        let input = message(|input| str_field(1, text, input));
        bytes_field(19, &input, step);
        int_field(4, 3, step);
    })
}

/// A planner reply: `Step.planner_response` (field 20) with thinking (3) and text (1); `calls` are announced tool
/// calls `(id, name, args)` at field 7. Status is done (3).
pub fn planner_step(text: &str, thinking: &str, calls: &[(&str, &str, &str)]) -> Vec<u8> {
    message(|step| {
        let planner = message(|planner| {
            str_field(1, text, planner);
            str_field(3, thinking, planner);
            for (id, name, args) in calls {
                let call = message(|call| {
                    str_field(1, id, call);
                    str_field(2, name, call);
                    str_field(3, args, call);
                });
                bytes_field(7, &call, planner);
            }
        });
        bytes_field(20, &planner, step);
        int_field(4, 3, step);
    })
}

/// A finished shell command: `Step.run_command` (field 28) with its exit code (6) and combined output (21.1), and
/// the matching tool call in `metadata`.
pub fn command_step(id: &str, command: &str, exit_code: u64, output: &str, seconds: u64) -> Vec<u8> {
    message(|step| {
        let run = message(|run| {
            str_field(1, command, run);
            int_field(6, exit_code, run);
            let combined = message(|combined| str_field(1, output, combined));
            bytes_field(21, &combined, run);
        });
        bytes_field(28, &run, step);
        let meta = metadata(seconds, Some((id, "run_command", "{}")));
        bytes_field(5, &meta, step);
        int_field(4, 3, step);
    })
}

/// A failed file write: `Step.write_to_file` (field 23), status error (7), and an `error` (field 31) with a
/// user-facing message (1).
pub fn failed_edit_step(id: &str, path: &str, error: &str, seconds: u64) -> Vec<u8> {
    message(|step| {
        let write = message(|write| str_field(1, path, write));
        bytes_field(23, &write, step);
        let details = message(|details| str_field(1, error, details));
        bytes_field(31, &details, step);
        let meta = metadata(seconds, Some((id, "write_to_file", "{}")));
        bytes_field(5, &meta, step);
        int_field(4, 7, step);
    })
}

/// A file view with its content: `Step.view_file` (field 14), with the path (1) and content (4), done.
pub fn view_step(id: &str, path: &str, content: &str, seconds: u64) -> Vec<u8> {
    message(|step| {
        let view = message(|view| {
            str_field(1, path, view);
            str_field(4, content, view);
        });
        bytes_field(14, &view, step);
        let meta = metadata(seconds, Some((id, "view_file", "{}")));
        bytes_field(5, &meta, step);
        int_field(4, 3, step);
    })
}

/// Creates a conversation database with one `steps` row per payload, indexed from 0.
pub fn write_conversation(path: &Path, steps: &[Vec<u8>]) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_payload BLOB)").unwrap();
    for (index, payload) in steps.iter().enumerate() {
        conn.execute(
            "INSERT INTO steps (idx, step_payload) VALUES (?1, ?2)",
            (i64::try_from(index).unwrap(), payload.as_slice()),
        )
        .unwrap();
    }
}

/// Adds one `gen_metadata` row naming the model a call was sent with.
pub fn write_model(path: &Path, index: i64, model_name: &str) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("CREATE TABLE IF NOT EXISTS gen_metadata (idx INTEGER PRIMARY KEY, data BLOB)")
        .unwrap();
    let request = message(|request| str_field(28, model_name, request));
    let data = message(|data| bytes_field(3, &request, data));
    conn.execute("INSERT INTO gen_metadata (idx, data) VALUES (?1, ?2)", (index, data.as_slice())).unwrap();
}

/// Creates the CLI summaries database with one row per `(conversation id, title, workspace uri)`.
pub fn write_summaries(path: &Path, rows: &[(&str, &str, &str)]) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT NOT NULL)",
    )
    .unwrap();
    for (id, title, uri) in rows {
        let uris = format!("[\"{uri}\"]");
        conn.execute(
            "INSERT INTO conversation_summaries (conversation_id, title, workspace_uris) VALUES (?1, ?2, ?3)",
            (id, title, uris),
        )
        .unwrap();
    }
}
