// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Access to one Cursor conversation's `store.db`: its chat metadata (`meta["0"]`, hex-encoded JSON) and its blobs.
//! Ported from Codeg's `open_store`, `read_chat_meta`, `read_blob` and the hex helpers (cursor.rs 370-518), with
//! the read-write fallback left out: Dirigent never writes, so a store that cannot be opened read-only is skipped.

use std::path::Path;

use rusqlite::Connection;
use serde_json::Value;

use crate::sqlite;
use crate::timestamp::value_ms;

/// The chat metadata of one conversation, from `meta["0"]`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct ChatMeta {
    /// The name the user or Cursor gave the chat.
    pub(super) name: Option<String>,
    /// `createdAt`, milliseconds since the Unix epoch (a number or an RFC 3339 string).
    pub(super) created_ms: Option<i64>,
    /// `lastUsedModel`.
    pub(super) last_used_model: Option<String>,
    /// `latestRootBlobId`, decoded from hex to the raw blob id.
    pub(super) root_blob: Option<Vec<u8>>,
    /// Whether the chat is a sub-agent's (`subagentInfo` is present); sub-agent chats are not listed.
    pub(super) is_subagent: bool,
}

/// An open, read-only conversation store.
pub(super) struct Store {
    conn: Connection,
}

impl Store {
    /// Opens `path` read-only. `None` when the file is missing, cannot be read, or has no `meta` table.
    pub(super) fn open(path: &Path) -> Option<Self> {
        let conn = sqlite::open_read_only(path).ok()?;
        Some(Self { conn })
    }

    /// The chat metadata. `None` when `meta["0"]` is absent or does not decode.
    pub(super) fn chat_meta(&self) -> Option<ChatMeta> {
        let raw: String =
            self.conn.query_row("SELECT value FROM meta WHERE key = '0'", [], |row| row.get(0)).ok()?;
        let json = if raw.trim_start().starts_with('{') {
            raw
        } else {
            String::from_utf8(hex_decode(raw.trim())?).ok()?
        };
        let value: Value = serde_json::from_str(&json).ok()?;
        Some(ChatMeta {
            name: text_of(value.get("name")),
            created_ms: value.get("createdAt").and_then(value_ms),
            last_used_model: text_of(value.get("lastUsedModel")),
            root_blob: value.get("latestRootBlobId").and_then(Value::as_str).and_then(hex_decode),
            is_subagent: value.get("subagentInfo").is_some_and(|info| !info.is_null()),
        })
    }

    /// The data of blob `id` (raw id bytes), if the store holds it.
    pub(super) fn blob(&self, id: &[u8]) -> Option<Vec<u8>> {
        self.conn
            .query_row("SELECT data FROM blobs WHERE id = ?1", [hex_encode(id)], |row| {
                row.get::<_, Vec<u8>>(0)
            })
            .ok()
    }
}

/// A string value that is not blank, unchanged.
fn text_of(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|text| !text.trim().is_empty()).map(str::to_owned)
}

/// Lowercase hex of `bytes`.
pub(super) fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Bytes of a hex string; `None` for odd length, empty input or a non-hex digit.
pub(super) fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}
