//! Schema tests for migration 0002 (CV-02): fresh databases, upgrades of P0 databases, cascades, CHECKs and
//! version guards. Real SQLite files in a temporary directory; no network, no agents.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::path::{Path, PathBuf};

use dirigent_store::{Store, StoreError};
use rusqlite::{Connection, params};

const P0_SCHEMA: &str = include_str!("../migrations/0001_initial.sql");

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

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).expect("table_info");
    stmt.query_map([], |row| row.get::<_, String>(1))
        .expect("query")
        .map(|c| c.expect("column name"))
        .collect()
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [name], |row| {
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

fn insert_project(conn: &Connection, id: &str, path: &str) {
    conn.execute(
        "INSERT INTO projects (id, name, path, created_at_ms, updated_at_ms) VALUES (?1, 'Name', ?2, 1, 1)",
        params![id, path],
    )
    .expect("insert project");
}

fn insert_script(
    conn: &Connection,
    id: &str,
    project_id: &str,
    kind: &str,
    name: &str,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO project_scripts (id, project_id, kind, name, command) VALUES (?1, ?2, ?3, ?4, 'make')",
        params![id, project_id, kind, name],
    )
}

fn insert_attachment(conn: &Connection, id: &str, kind: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO attachments (id, sha256, name, mime, kind, size, created_at_ms)
         VALUES (?1, 'abc', 'file', 'text/plain', ?2, 3, 1)",
        params![id, kind],
    )
}

/// Test 1: a fresh database reports version 2, has every table and the 13 new `sessions` columns.
#[test]
fn fresh_database_is_version_two_with_all_tables() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let conn = raw(&path);

    assert_eq!(schema_version(&conn), 10);
    for table in ["projects", "project_scripts", "queue_items", "attachments", "attachment_refs"] {
        assert!(table_exists(&conn, table), "missing table {table}");
    }

    let cols = columns(&conn, "sessions");
    let new_cols = [
        "agent_session_id",
        "agent_binding",
        "profile",
        "project_id",
        "archived_at_ms",
        "title_source",
        "forked_from",
        "pending_context",
        "detail",
        "queue_paused",
        "activity_at_ms",
        "activity_outcome",
        "activity_unhandled",
    ];
    assert_eq!(new_cols.len(), 13);
    for col in new_cols {
        assert!(cols.iter().any(|c| c == col), "sessions is missing column {col}");
    }
}

/// Test 2: a P0 database (migration 0001 only, with rows) upgrades in place and keeps its rows with defaults.
#[test]
fn p0_database_upgrades_and_keeps_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    {
        let conn = raw(&path);
        conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
            .expect("bookkeeping");
        conn.execute_batch(P0_SCHEMA).expect("apply 0001");
        conn.execute("INSERT INTO schema_version (version) VALUES (1)", []).expect("record 1");
        insert_session(&conn, "p0-session");
        conn.execute("INSERT INTO events (session_id, seq, payload) VALUES ('p0-session', 1, '{}')", [])
            .expect("insert event");
    }

    let _store = Store::open(&path).expect("upgrade P0 database");
    let conn = raw(&path);
    assert_eq!(schema_version(&conn), 10);

    let (title, title_source, queue_paused, activity_unhandled): (String, String, i64, i64) = conn
        .query_row(
            "SELECT title, title_source, queue_paused, activity_unhandled FROM sessions WHERE id = 'p0-session'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .expect("P0 session row survives");
    assert_eq!(title, "Title");
    assert_eq!(title_source, "default");
    assert_eq!(queue_paused, 0);
    assert_eq!(activity_unhandled, 0);

    let events: i64 = conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0)).expect("events");
    assert_eq!(events, 1, "P0 event log stays readable");
}

/// Test 3: deleting a session removes its queue items and attachment references, not the attachment itself;
/// deleting a project clears `sessions.project_id` and removes its scripts.
#[test]
fn deletes_cascade_as_specified() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let conn = raw(&path);

    insert_session(&conn, "s1");
    conn.execute(
        "INSERT INTO queue_items (id, session_id, position, text, created_at_ms) VALUES ('q1', 's1', 0, 'hi', 1)",
        [],
    )
    .expect("queue item");
    insert_attachment(&conn, "a1", "text").expect("attachment");
    conn.execute("INSERT INTO attachment_refs (attachment_id, session_id) VALUES ('a1', 's1')", [])
        .expect("ref");

    conn.execute("DELETE FROM sessions WHERE id = 's1'", []).expect("delete session");
    let queued: i64 = conn.query_row("SELECT COUNT(*) FROM queue_items", [], |r| r.get(0)).expect("count");
    let refs: i64 = conn.query_row("SELECT COUNT(*) FROM attachment_refs", [], |r| r.get(0)).expect("count");
    let atts: i64 = conn.query_row("SELECT COUNT(*) FROM attachments", [], |r| r.get(0)).expect("count");
    assert_eq!(queued, 0, "queue items cascade");
    assert_eq!(refs, 0, "attachment refs cascade");
    assert_eq!(atts, 1, "attachment row is kept");

    insert_project(&conn, "p1", "/tmp/project");
    insert_session(&conn, "s2");
    conn.execute("UPDATE sessions SET project_id = 'p1' WHERE id = 's2'", []).expect("link");
    insert_script(&conn, "sc1", "p1", "run", "serve").expect("script");

    conn.execute("DELETE FROM projects WHERE id = 'p1'", []).expect("delete project");
    let project_id: Option<String> = conn
        .query_row("SELECT project_id FROM sessions WHERE id = 's2'", [], |r| r.get(0))
        .expect("session survives");
    assert_eq!(project_id, None, "project_id is cleared");
    let scripts: i64 =
        conn.query_row("SELECT COUNT(*) FROM project_scripts", [], |r| r.get(0)).expect("count");
    assert_eq!(scripts, 0, "scripts cascade");
}

/// Test 4: CHECK constraints refuse attachment kind `video` and script kind `other`; `(project_id, name)` and
/// `projects.path` are unique.
#[test]
fn checks_and_uniques_hold() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let conn = raw(&path);

    assert!(insert_attachment(&conn, "v1", "video").is_err(), "video kind must be refused");
    assert!(insert_attachment(&conn, "i1", "image").is_ok());

    insert_project(&conn, "p1", "/tmp/a");
    assert!(insert_script(&conn, "x1", "p1", "other", "bad").is_err(), "script kind other must be refused");
    assert!(insert_script(&conn, "sc1", "p1", "setup", "install").is_ok());
    assert!(insert_script(&conn, "sc2", "p1", "run", "install").is_err(), "(project_id, name) is unique");

    let dup_path = conn.execute(
        "INSERT INTO projects (id, name, path, created_at_ms, updated_at_ms) VALUES ('p2', 'Other', '/tmp/a', 1, 1)",
        [],
    );
    assert!(dup_path.is_err(), "projects.path is unique");
}

/// Test 5: reopening applies nothing twice; a database at version 10 fails with `SchemaTooNew`.
#[test]
fn reopen_is_idempotent_and_newer_schema_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    {
        let _store = Store::open(&path).expect("first open");
    }
    {
        let _store = Store::open(&path).expect("reopen");
    }
    let conn = raw(&path);
    let rows: i64 = conn.query_row("SELECT COUNT(*) FROM schema_version", [], |r| r.get(0)).expect("rows");
    assert_eq!(rows, 10, "each migration recorded once");
    conn.execute("INSERT INTO schema_version (version) VALUES (11)", []).expect("simulate v11");
    drop(conn);

    match Store::open(&path) {
        Err(StoreError::SchemaTooNew { found: 11, supported: 10 }) => {}
        Err(other) => panic!("expected SchemaTooNew, got {other:?}"),
        Ok(_) => panic!("database at version 9 must not open"),
    }
}
