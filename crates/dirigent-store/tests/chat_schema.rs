//! Schema tests for migration 0004 (CX1): fresh and upgraded databases, cascades from sessions, reopen.
//! Real SQLite files in a temporary directory; no network, no agents.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::path::{Path, PathBuf};

use dirigent_store::Store;
use rusqlite::Connection;

const SCHEMA_0001: &str = include_str!("../migrations/0001_initial.sql");
const SCHEMA_0002: &str = include_str!("../migrations/0002_conversation.sql");
const SCHEMA_0003: &str = include_str!("../migrations/0003_catalog.sql");

/// Raw connection with the same pragmas the store uses, so cascades behave as in production.
fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open raw connection");
    conn.pragma_update(None, "foreign_keys", true).expect("enable foreign keys");
    conn
}

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("dirigent.db")
}

fn schema_version(conn: &Connection) -> i64 {
    conn.query_row("SELECT MAX(version) FROM schema_version", [], |row| row.get(0)).expect("version")
}

fn object_exists(conn: &Connection, kind: &str, name: &str) -> bool {
    conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = ?1 AND name = ?2", [kind, name], |row| {
        row.get::<_, i64>(0)
    })
    .expect("sqlite_master")
        == 1
}

fn insert_session(conn: &Connection, id: &str) {
    conn.execute(
        "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms)
         VALUES (?1, 'agent', 'Title', '/tmp/work', '{}', 'idle', 1000, 1000)",
        [id],
    )
    .expect("insert session");
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |row| row.get(0)).expect("count")
}

/// Test 1: a fresh database is version 6, has the four chat tables and the tag index.
#[test]
fn fresh_database_has_chat_tables_and_index() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let conn = raw(&path);

    assert_eq!(schema_version(&conn), 14);
    for table in ["quick_messages", "session_tags", "session_mentions", "share_links"] {
        assert!(object_exists(&conn, "table", table), "missing table {table}");
    }
    assert!(object_exists(&conn, "index", "session_tags_by_tag"), "missing index session_tags_by_tag");
}

/// Test 2: a database at migration 0003 with one session row upgrades in place; the row survives.
#[test]
fn version_three_database_upgrades_and_keeps_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    {
        let conn = raw(&path);
        conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
            .expect("bookkeeping");
        for (version, sql) in [(1, SCHEMA_0001), (2, SCHEMA_0002), (3, SCHEMA_0003)] {
            conn.execute_batch(sql).expect("apply migration");
            conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [version]).expect("record");
        }
        insert_session(&conn, "old-session");
    }

    let _store = Store::open(&path).expect("upgrade v3 database");
    let conn = raw(&path);
    assert_eq!(schema_version(&conn), 14);
    let title: String = conn
        .query_row("SELECT title FROM sessions WHERE id = 'old-session'", [], |r| r.get(0))
        .expect("session row survives");
    assert_eq!(title, "Title");
    assert!(object_exists(&conn, "table", "share_links"));
}

/// Test 3: deleting a session removes its rows from `session_tags`, `session_mentions` and `share_links`.
#[test]
fn deleting_session_cascades_to_chat_tables() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let conn = raw(&path);

    insert_session(&conn, "s1");
    insert_session(&conn, "s2");
    conn.execute("INSERT INTO session_tags (session_id, tag) VALUES ('s1', 'alpha')", []).expect("tag");
    conn.execute(
        "INSERT INTO session_mentions (from_session, to_session, message_seq, created_at_ms)
         VALUES ('s1', 's2', 1, 1)",
        [],
    )
    .expect("mention");
    conn.execute(
        "INSERT INTO share_links (id, session_id, token_hash, created_at_ms, expires_at_ms)
         VALUES ('l1', 's1', x'00', 1, 2)",
        [],
    )
    .expect("share link");

    conn.execute("DELETE FROM sessions WHERE id = 's1'", []).expect("delete session");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM session_tags"), 0, "tags cascade");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM session_mentions"), 0, "mentions cascade");
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM share_links"), 0, "share links cascade");
}

/// Test 4: opening the store twice is a no-op the second time; each migration is recorded once.
#[test]
fn reopening_is_a_no_op() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    {
        let _store = Store::open(&path).expect("first open");
    }
    {
        let _store = Store::open(&path).expect("second open");
    }
    let conn = raw(&path);
    assert_eq!(schema_version(&conn), 14);
    assert_eq!(count(&conn, "SELECT COUNT(*) FROM schema_version"), 14, "each migration recorded once");
}
