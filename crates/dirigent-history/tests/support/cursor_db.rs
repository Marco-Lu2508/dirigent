//! Builds synthetic Cursor conversation stores (`store.db`) for the H17 tests: hand-written rows and a small protobuf
//! encoder (the H1 test encoder is private to its test file).
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use rusqlite::Connection;

/// Appends a base-128 varint.
pub fn put_varint(out: &mut Vec<u8>, mut value: u64) {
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

/// Appends a varint field.
pub fn put_int(out: &mut Vec<u8>, field: u32, value: u64) {
    put_varint(out, u64::from(field) << 3);
    put_varint(out, value);
}

/// Appends a length-delimited field (bytes, string or embedded message).
pub fn put_bytes(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    put_varint(out, (u64::from(field) << 3) | 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// Appends a string field.
pub fn put_str(out: &mut Vec<u8>, field: u32, text: &str) {
    put_bytes(out, field, text.as_bytes());
}

/// Blobs to store: each is an id and its data.
pub type Blobs = Vec<(Vec<u8>, Vec<u8>)>;

/// The 16-byte blob id of synthetic blob `n`.
pub fn blob_id(n: u8) -> Vec<u8> {
    let mut id = vec![0xb1; 16];
    id[15] = n;
    id
}

/// Lowercase hex, as the store keeps blob ids and the chat metadata.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Writes a store at `path`. `chat` is the metadata JSON, stored hex-encoded under `meta["0"]`; `blobs` are stored
/// under their ids.
pub fn write_store(path: &Path, chat: &str, blobs: &[(Vec<u8>, Vec<u8>)]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(path);
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE blobs (id TEXT PRIMARY KEY, data BLOB); CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);",
    )
    .unwrap();
    conn.execute("INSERT INTO meta (key, value) VALUES ('0', ?1)", [hex(chat.as_bytes())]).unwrap();
    for (id, data) in blobs {
        conn.execute("INSERT INTO blobs (id, data) VALUES (?1, ?2)", (hex(id), data.as_slice())).unwrap();
    }
}

/// Chat metadata JSON: the name (or none), the root blob id, the model and the sub-agent marker.
pub fn chat_json(name: Option<&str>, root: &[u8], sub_agent: bool) -> String {
    let name = name.map_or_else(|| "null".to_owned(), |name| format!("\"{name}\""));
    let sub = if sub_agent { "{\"parentChatId\":\"x\"}" } else { "null" };
    format!(
        "{{\"agentId\":\"a-1\",\"latestRootBlobId\":\"{}\",\"name\":{name},\"createdAt\":1767225600000,\
         \"mode\":\"default\",\"lastUsedModel\":\"claude-sonnet-4.5\",\"subagentInfo\":{sub}}}",
        hex(root)
    )
}

/// The conversation of a turn that holds a user prompt, a thought, a shell call and an answer. The turn's blob id
/// is `blob_id(base)`; its step and prompt blobs follow it. Returns the turn id and every blob to store.
pub fn turn_blobs(base: u8) -> (Vec<u8>, Blobs) {
    let (turn, user, think, tool, text) =
        (blob_id(base), blob_id(base + 1), blob_id(base + 2), blob_id(base + 3), blob_id(base + 4));
    let mut prompt = Vec::new();
    put_str(&mut prompt, 1, "Fix the parser");
    let mut thought = Vec::new();
    put_str(&mut thought, 1, "Check the store first");
    let step_thought = wrap(3, &thought);
    let mut shell_args = Vec::new();
    put_str(&mut shell_args, 1, "ls -la");
    let mut success = Vec::new();
    put_int(&mut success, 3, 0);
    put_str(&mut success, 10, "total 0");
    let mut result = Vec::new();
    put_bytes(&mut result, 1, &success);
    let mut shell = Vec::new();
    put_bytes(&mut shell, 1, &shell_args);
    put_bytes(&mut shell, 2, &result);
    let mut call = Vec::new();
    put_str(&mut call, 57, "call-1");
    put_bytes(&mut call, 1, &shell);
    let step_tool = wrap(2, &call);
    let mut answer = Vec::new();
    put_str(&mut answer, 1, "All done.");
    let step_text = wrap(1, &answer);
    let mut agent = Vec::new();
    put_bytes(&mut agent, 1, &user);
    put_bytes(&mut agent, 2, &think);
    put_bytes(&mut agent, 2, &tool);
    put_bytes(&mut agent, 2, &text);
    let turn_message = wrap(1, &agent);
    let blobs = vec![
        (turn.clone(), turn_message),
        (user, prompt),
        (think, step_thought),
        (tool, step_tool),
        (text, step_text),
    ];
    (turn, blobs)
}

fn wrap(field: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    put_bytes(&mut out, field, body);
    out
}

/// A root state with the given turn blob ids, a repository and a start time.
pub fn root_state(turns: &[Vec<u8>]) -> Vec<u8> {
    let mut root = Vec::new();
    for turn in turns {
        put_bytes(&mut root, 8, turn);
    }
    let mut tracked = Vec::new();
    put_str(&mut tracked, 1, "/home/dev/demo");
    put_str(&mut tracked, 2, "main");
    put_bytes(&mut root, 21, &tracked);
    put_int(&mut root, 26, 1_767_225_600_000);
    root
}
