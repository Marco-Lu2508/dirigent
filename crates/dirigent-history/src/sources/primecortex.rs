//! `PrimeCortex`: one SQLite database, `primecortex.chat.db`, holding every session.
//!
//! Format (from `PrimeCortex` `primecortex-core/src/session_store.rs`, schema v2):
//! `sessions(id, parent_id, title, state, provider, model, cwd, created_at, updated_at)`
//! (timestamps are unix **seconds**; the database may additionally carry a
//! `wire_id` column from the v1→v2 migration) and
//! `messages(session_id, seq, payload_json)`, where the payload is a
//! `primecortex_types::Message`: `{role: "user"|"assistant"|"system"|"tool",
//! content: [{type: "text", text} | {type: "thinking", text} |
//! {type: "tool_call", id, name, arguments} | {type: "tool_result", tool_call_id,
//! name, content, is_error}]}`.
//!
//! The data directory resolves like `PrimeCortex` itself: `$PRIMECORTEX_DATA_DIR`
//! when set, else `$XDG_DATA_HOME/primecortex`, else `./primecortex-data`.
//! The database is one shared file, so `locate` is `None` and every change
//! rescans (the same choice as the Hermes source).

use std::path::{Path, PathBuf};

use dirigent_types::AgentId;

use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::SourceLocation;
use crate::source::{HistorySource, LoadedSession, ScanEntry};
use crate::sqlite;

/// The agent id of `PrimeCortex` (the catalog id).
pub const AGENT_ID: &str = "primecortex";

/// The database file inside the `PrimeCortex` data directory.
const DATABASE_FILE: &str = "primecortex.chat.db";

/// Reads `PrimeCortex`' `primecortex.chat.db`.
#[derive(Debug, Clone)]
pub struct PrimeCortexSource {
    agent_id: AgentId,
    database: Option<PathBuf>,
}

impl PrimeCortexSource {
    /// Reads the database resolved from `env` (see the module documentation).
    #[must_use]
    pub fn new(env: &SourceEnv) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), database: Some(resolve_database(env)) }
    }

    /// Reads the database in the given data directory.
    #[must_use]
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Self {
        Self { agent_id: AgentId::new(AGENT_ID), database: Some(data_dir.into().join(DATABASE_FILE)) }
    }

    /// The database file, when the data directory resolves.
    #[must_use]
    pub fn database(&self) -> Option<&Path> {
        self.database.as_deref()
    }

    fn read(location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        let path = location.path.clone();
        let id = location
            .entry
            .as_deref()
            .ok_or_else(|| HistoryError::NotFound(path.display().to_string()))?
            .to_owned();
        let conn = sqlite::open_read_only(&path)?;
        let row = db::session(&conn, &id).map_err(|err| query_error(&path, &err))?;
        let Some(row) = row else { return Err(HistoryError::NotFound(id)) };
        let payloads = db::messages(&conn, &id).map_err(|err| query_error(&path, &err))?;
        let folded = fold::fold(&payloads);
        let meta = summary(&row, &path, &folded.transcript, folded.first_prompt, &location.clone());
        Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: folded.skipped })
    }
}

impl HistorySource for PrimeCortexSource {
    fn agent_id(&self) -> &AgentId {
        &self.agent_id
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        match self.database() {
            Some(path) => vec![path.to_path_buf(), sqlite::wal_path(path)],
            None => Vec::new(),
        }
    }

    fn scan(&self) -> Result<Vec<ScanEntry>, HistoryError> {
        let Some(path) = self.database() else { return Ok(Vec::new()) };
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let conn = sqlite::open_read_only(path)?;
        let rows = db::sessions(&conn).map_err(|err| query_error(path, &err))?;
        Ok(rows
            .iter()
            .filter(|row| row.n_messages > 0)
            .map(|row| ScanEntry { location: SourceLocation::entry(path, row.id.clone()), stamp: stamp(row) })
            .collect())
    }

    fn load(&self, location: &SourceLocation) -> Result<LoadedSession, HistoryError> {
        Self::read(location)
    }
}

/// `$PRIMECORTEX_DATA_DIR`, else `$XDG_DATA_HOME/primecortex`, else `./primecortex-data`.
fn resolve_database(env: &SourceEnv) -> PathBuf {
    if let Some(dir) = env.var("PRIMECORTEX_DATA_DIR").and_then(|v| v.to_str()).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join(DATABASE_FILE);
    }
    if let Some(base) = env.var("XDG_DATA_HOME").and_then(|v| v.to_str()).filter(|v| !v.is_empty()) {
        return PathBuf::from(base).join("primecortex").join(DATABASE_FILE);
    }
    PathBuf::from("./primecortex-data").join(DATABASE_FILE)
}

fn query_error(path: &Path, err: &rusqlite::Error) -> HistoryError {
    HistoryError::io(path, std::io::Error::other(err.to_string()))
}

/// Unix seconds as milliseconds; non-positive values fall back to 0.
fn secs_to_ms(secs: i64) -> i64 {
    secs.saturating_mul(1000).max(0)
}

/// The stamp of a session: its message count (`len`) and last activity (`modified_ms`).
fn stamp(row: &db::SessionRow) -> crate::meta::SourceStamp {
    crate::meta::SourceStamp {
        len: u64::try_from(row.n_messages).unwrap_or(0),
        modified_ms: secs_to_ms(row.updated_at),
    }
}

/// The summary of a session. Title from the row, else the first prompt.
/// `created_at`/`updated_at` are unix seconds in the `PrimeCortex` schema.
fn summary(
    row: &db::SessionRow,
    _path: &Path,
    transcript: &dirigent_types::Transcript,
    first_prompt: Option<String>,
    location: &SourceLocation,
) -> crate::meta::SessionMeta {
    let stamp = stamp(row);
    let title = row
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_owned)
        .or(first_prompt);
    let mut models = Vec::new();
    if let Some(model) = row.model.as_deref() {
        crate::meta::push_unique_model(&mut models, model);
    }
    crate::meta::SessionMeta {
        key: crate::meta::SessionKey::new(AGENT_ID, row.id.clone()),
        title,
        cwd: Some(row.cwd.clone()),
        git_branch: None,
        models,
        created_at_ms: secs_to_ms(row.created_at),
        updated_at_ms: secs_to_ms(row.updated_at),
        message_count: fold::message_count(transcript),
        usage: dirigent_types::TokenUsage::default(),
        parent: row.parent_id.as_deref().map(|parent| crate::meta::SessionKey::new(AGENT_ID, parent)),
        location: location.clone(),
        stamp,
    }
}

mod db {
    //! Column-tolerant SQL over the `PrimeCortex` `primecortex.chat.db`.

    use rusqlite::Connection;

    use crate::sqlite;

    /// One `sessions` row with its message count.
    #[derive(Debug, Default)]
    pub(super) struct SessionRow {
        pub id: String,
        pub parent_id: Option<String>,
        pub title: Option<String>,
        pub model: Option<String>,
        pub cwd: String,
        pub created_at: i64,
        pub updated_at: i64,
        pub n_messages: i64,
    }

    /// Every session, sorted by id. A database without the `sessions` table reads as no rows.
    pub(super) fn sessions(conn: &Connection) -> rusqlite::Result<Vec<SessionRow>> {
        let Some(cols) = sqlite::columns(conn, "sessions") else { return Ok(Vec::new()) };
        if !cols.contains("id") || !cols.contains("cwd") {
            return Ok(Vec::new());
        }
        let pick = |name: &str| -> String {
            if cols.contains(name) { format!("s.{name}") } else { "NULL".to_owned() }
        };
        let sql = format!(
            "SELECT s.id, {}, {}, {}, s.cwd, {}, {}, \
             (SELECT COUNT(*) FROM messages m WHERE m.session_id = s.id) \
             FROM sessions s ORDER BY s.id",
            pick("parent_id"),
            pick("title"),
            pick("model"),
            pick("created_at"),
            pick("updated_at"),
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], row)?;
        rows.collect()
    }

    /// The one session named `id`, if it exists.
    pub(super) fn session(conn: &Connection, id: &str) -> rusqlite::Result<Option<SessionRow>> {
        let Some(cols) = sqlite::columns(conn, "sessions") else { return Ok(None) };
        if !cols.contains("id") || !cols.contains("cwd") {
            return Ok(None);
        }
        let pick = |name: &str| -> String {
            if cols.contains(name) { format!("s.{name}") } else { "NULL".to_owned() }
        };
        let sql = format!(
            "SELECT s.id, {}, {}, {}, s.cwd, {}, {}, \
             (SELECT COUNT(*) FROM messages m WHERE m.session_id = s.id) \
             FROM sessions s WHERE s.id = ?1",
            pick("parent_id"),
            pick("title"),
            pick("model"),
            pick("created_at"),
            pick("updated_at"),
        );
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_row([id], row).optional()
    }

    fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRow> {
        Ok(SessionRow {
            id: r.get(0)?,
            parent_id: r.get(1)?,
            title: r.get(2)?,
            model: r.get(3)?,
            cwd: r.get(4)?,
            created_at: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
            updated_at: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
            n_messages: r.get(7)?,
        })
    }

    /// The `payload_json` rows of one session, in `seq` order. A database without
    /// the `messages` table reads as no rows.
    pub(super) fn messages(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<String>> {
        let Some(cols) = sqlite::columns(conn, "messages") else { return Ok(Vec::new()) };
        if !cols.contains("session_id") || !cols.contains("payload_json") {
            return Ok(Vec::new());
        }
        let order = if cols.contains("seq") { "ORDER BY seq" } else { "" };
        let sql = format!("SELECT payload_json FROM messages WHERE session_id = ?1 {order}");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([session_id], |r| r.get::<_, String>(0))?;
        rows.collect()
    }

    trait OptionalExt<T> {
        fn optional(self) -> rusqlite::Result<Option<T>>;
    }

    impl<T> OptionalExt<T> for rusqlite::Result<T> {
        fn optional(self) -> rusqlite::Result<Option<T>> {
            match self {
                Ok(value) => Ok(Some(value)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(error) => Err(error),
            }
        }
    }
}

mod fold {
    //! Folds `PrimeCortex` messages into a transcript, in `seq` order.

    use dirigent_types::{
        MessageId, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, Transcript,
        TranscriptItem,
    };

    use crate::text::title_from_text;

    /// The result of folding a session's payloads.
    pub(super) struct Folded {
        pub transcript: Transcript,
        pub first_prompt: Option<String>,
        pub skipped: u32,
    }

    /// Folds the `payload_json` values of one session.
    pub(super) fn fold(payloads: &[String]) -> Folded {
        let mut folder = Folder::default();
        for payload in payloads {
            folder.message(payload);
        }
        Folded { transcript: folder.transcript, first_prompt: folder.first_prompt, skipped: folder.skipped }
    }

    /// Counts the user and agent messages of a transcript.
    pub(super) fn message_count(transcript: &Transcript) -> u32 {
        let count = transcript
            .items
            .iter()
            .filter(|item| {
                matches!(item, TranscriptItem::UserMessage { .. } | TranscriptItem::AgentMessage { .. })
            })
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    #[derive(Default)]
    struct Folder {
        transcript: Transcript,
        first_prompt: Option<String>,
        skipped: u32,
        next: u64,
    }

    impl Folder {
        fn id(&mut self) -> MessageId {
            self.next += 1;
            MessageId::new(format!("primecortex:{}", self.next))
        }

        fn push(&mut self, kind: &SessionEventKind) {
            self.transcript.apply(kind);
        }

        fn message(&mut self, payload: &str) {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
                self.skipped += 1;
                return;
            };
            let role = value.get("role").and_then(serde_json::Value::as_str).unwrap_or_default();
            let parts =
                value.get("content").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
            match role {
                "user" => {
                    let text = text_of(&parts);
                    if text.is_empty() {
                        return;
                    }
                    if self.first_prompt.is_none() {
                        self.first_prompt = title_from_text(&text);
                    }
                    let id = self.id();
                    self.push(&SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                        id,
                        text,
                        attachments: Vec::new(),
                    }));
                }
                "assistant" => {
                    for part in &parts {
                        self.part(part);
                    }
                }
                "tool" => {
                    for part in &parts {
                        if part.get("type").and_then(serde_json::Value::as_str) == Some("tool_result") {
                            self.result(part);
                        }
                    }
                }
                _ => {}
            }
        }

        fn part(&mut self, part: &serde_json::Value) {
            match part.get("type").and_then(serde_json::Value::as_str) {
                Some("text") => {
                    let text = part.get("text").and_then(serde_json::Value::as_str).unwrap_or_default();
                    if !text.is_empty() {
                        let id = self.id();
                        self.push(&SessionEventKind::AgentMessageChunk { id, text: text.to_owned() });
                    }
                }
                Some("thinking") => {
                    let text = part.get("text").and_then(serde_json::Value::as_str).unwrap_or_default();
                    if !text.is_empty() {
                        let id = self.id();
                        self.push(&SessionEventKind::ThoughtChunk { id, text: text.to_owned() });
                    }
                }
                Some("tool_call") => {
                    let call_id = part.get("id").and_then(serde_json::Value::as_str).unwrap_or_default();
                    let name = part.get("name").and_then(serde_json::Value::as_str).unwrap_or_default();
                    let arguments = part.get("arguments").cloned().unwrap_or(serde_json::Value::Null);
                    self.push(&SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
                        id: ToolCallId::new(call_id.to_owned()),
                        title: name.to_owned(),
                        kind: dirigent_types::ToolKind::Other,
                        status: ToolCallStatus::Pending,
                        content: Vec::new(),
                        locations: Vec::new(),
                        raw_input: Some(arguments),
                    })));
                }
                _ => {}
            }
        }

        fn result(&mut self, part: &serde_json::Value) {
            let call_id = part.get("tool_call_id").and_then(serde_json::Value::as_str).unwrap_or_default();
            let failed = part.get("is_error").and_then(serde_json::Value::as_bool).unwrap_or(false);
            let content = part.get("content").cloned().unwrap_or(serde_json::Value::Null);
            let text = match &content {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let items =
                if text.is_empty() { Vec::new() } else { vec![dirigent_types::ToolContent::Text { text }] };
            self.push(&SessionEventKind::ToolCallUpdated(ToolCallUpdate {
                id: ToolCallId::new(call_id.to_owned()),
                title: None,
                kind: None,
                status: Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed }),
                content: Some(items),
                locations: None,
                raw_input: None,
            }));
        }
    }

    /// The concatenated text parts of a user message.
    fn text_of(parts: &[serde_json::Value]) -> String {
        parts
            .iter()
            .filter(|part| part.get("type").and_then(serde_json::Value::as_str) == Some("text"))
            .filter_map(|part| part.get("text").and_then(serde_json::Value::as_str))
            .collect::<Vec<_>>()
            .join("")
    }
}
