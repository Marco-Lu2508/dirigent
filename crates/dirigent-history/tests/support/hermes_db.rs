//! Builds synthetic Hermes `state.db` files for tests. The DDL is the subset of Hermes' schema 33 that the source
//! reads (`persistence/sqlite/_schema_ddl.py` in the Hermes install), with the same column names and types.
//! Every row is written by hand here; no real database is ever read.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use rusqlite::{Connection, params};

/// The schema subset: `sessions` and `messages` as Hermes 33 declares them, for the columns the source uses.
const DDL: &str = "
CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    model TEXT,
    model_config TEXT,
    title TEXT,
    parent_session_id TEXT,
    started_at REAL NOT NULL,
    ended_at REAL,
    end_reason TEXT,
    cwd TEXT,
    git_branch TEXT,
    input_tokens INTEGER DEFAULT 0,
    output_tokens INTEGER DEFAULT 0,
    cache_read_tokens INTEGER DEFAULT 0,
    cache_write_tokens INTEGER DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    role TEXT NOT NULL,
    content TEXT,
    tool_call_id TEXT,
    tool_calls TEXT,
    tool_name TEXT,
    timestamp REAL NOT NULL,
    finish_reason TEXT,
    reasoning TEXT,
    reasoning_content TEXT,
    active INTEGER NOT NULL DEFAULT 1,
    display_kind TEXT
);
";

/// A session row to insert. Times are epoch seconds.
pub struct Session<'a> {
    pub id: &'a str,
    pub title: Option<&'a str>,
    pub model: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub model_config: Option<&'a str>,
    pub parent: Option<&'a str>,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub archived: bool,
}

impl<'a> Session<'a> {
    /// A plain session started at `started_at` with no title, model or cwd.
    pub fn new(id: &'a str, started_at: f64) -> Self {
        Self {
            id,
            title: None,
            model: None,
            cwd: None,
            model_config: None,
            parent: None,
            started_at,
            ended_at: None,
            archived: false,
        }
    }
}

/// A message row to insert.
pub struct Message<'a> {
    pub session: &'a str,
    pub role: &'a str,
    pub content: Option<&'a str>,
    pub timestamp: f64,
    pub tool_calls: Option<&'a str>,
    pub tool_call_id: Option<&'a str>,
    pub tool_name: Option<&'a str>,
    pub reasoning: Option<&'a str>,
    pub finish_reason: Option<&'a str>,
    pub active: bool,
    pub display_kind: Option<&'a str>,
}

impl<'a> Message<'a> {
    /// An active message of `role` with `content` at `timestamp`; every optional column is empty.
    pub fn new(session: &'a str, role: &'a str, content: &'a str, timestamp: f64) -> Self {
        Self {
            session,
            role,
            content: Some(content),
            timestamp,
            tool_calls: None,
            tool_call_id: None,
            tool_name: None,
            reasoning: None,
            finish_reason: None,
            active: true,
            display_kind: None,
        }
    }
}

/// Creates a database at `path` with the schema and no rows.
pub fn create(path: &Path) -> Connection {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(DDL).unwrap();
    conn
}

pub fn insert_session(conn: &Connection, s: &Session<'_>) {
    conn.execute(
        "INSERT INTO sessions (id, source, model, model_config, title, parent_session_id, started_at, ended_at, \
         cwd, archived, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens) \
         VALUES (?1, 'cli', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, 0, 0)",
        params![
            s.id,
            s.model,
            s.model_config,
            s.title,
            s.parent,
            s.started_at,
            s.ended_at,
            s.cwd,
            i64::from(s.archived)
        ],
    )
    .unwrap();
}

pub fn insert_message(conn: &Connection, m: &Message<'_>) {
    conn.execute(
        "INSERT INTO messages (session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, \
         finish_reason, reasoning, active, display_kind) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            m.session,
            m.role,
            m.content,
            m.tool_call_id,
            m.tool_calls,
            m.tool_name,
            m.timestamp,
            m.finish_reason,
            m.reasoning,
            i64::from(m.active),
            m.display_kind
        ],
    )
    .unwrap();
}
