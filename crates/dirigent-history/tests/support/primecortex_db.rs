//! Builds synthetic `PrimeCortex` `primecortex.chat.db` files for tests. The DDL mirrors
//! the `PrimeCortex` `session_store.rs` schema v2; every row is written by hand here.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use rusqlite::{Connection, params};

/// The schema subset: `sessions` and `messages` as the `PrimeCortex` v2 schema declares them.
const DDL: &str = "
CREATE TABLE sessions (
    id TEXT PRIMARY KEY,
    parent_id TEXT,
    title TEXT,
    state TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    cwd TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE messages (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    payload_json TEXT NOT NULL,
    PRIMARY KEY (session_id, seq)
);
CREATE TABLE acp_sessions (
    wire_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE
);
";

/// A session row to insert. Times are unix seconds.
pub struct Session<'a> {
    pub id: &'a str,
    pub parent_id: Option<&'a str>,
    pub title: Option<&'a str>,
    pub model: &'a str,
    pub cwd: &'a str,
    pub created_at: i64,
    pub updated_at: i64,
}

impl<'a> Session<'a> {
    pub fn new(id: &'a str, cwd: &'a str) -> Self {
        Self {
            id,
            parent_id: None,
            title: None,
            model: "meta/muse-ember-1.1",
            cwd,
            created_at: 1_735_689_600,
            updated_at: 1_735_689_600,
        }
    }
}

/// Creates the database at `path` and returns the open connection.
pub fn create(path: &Path) -> Connection {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(DDL).unwrap();
    conn
}

/// Inserts one session row.
pub fn insert_session(conn: &Connection, session: &Session<'_>) {
    conn.execute(
        "INSERT INTO sessions (id, parent_id, title, state, provider, model, cwd, created_at, updated_at) \
         VALUES (?1, ?2, ?3, 'idle', 'lutzrouter', ?4, ?5, ?6, ?7)",
        params![
            session.id,
            session.parent_id,
            session.title,
            session.model,
            session.cwd,
            session.created_at,
            session.updated_at,
        ],
    )
    .unwrap();
}

/// Inserts one message payload (a `primecortex_types::Message` as JSON) at `seq`.
pub fn insert_message(conn: &Connection, session_id: &str, seq: i64, payload: &str) {
    conn.execute(
        "INSERT INTO messages (session_id, seq, payload_json) VALUES (?1, ?2, ?3)",
        params![session_id, seq, payload],
    )
    .unwrap();
}
