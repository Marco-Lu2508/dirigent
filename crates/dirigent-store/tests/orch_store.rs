//! CO1 store tests: migration 0004 (orchestration tables, session columns), the append-only audit log, the payload
//! key rule and the halt row. Real SQLite files in a temporary directory; synthetic data only.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::path::{Path, PathBuf};

use dirigent_store::orch::AuditAction;
use dirigent_store::{Store, StoreError};
use dirigent_types::{Actor, SessionId, UserId};
use rusqlite::Connection;
use serde_json::json;

const M1: &str = include_str!("../migrations/0001_initial.sql");
const M2: &str = include_str!("../migrations/0002_conversation.sql");
const M3: &str = include_str!("../migrations/0003_catalog.sql");

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("orch.db")
}

fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open raw connection");
    conn.pragma_update(None, "foreign_keys", true).expect("enable foreign keys");
    conn
}

fn user() -> Actor {
    Actor::User(UserId::new("user-1"))
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).expect("table_info");
    stmt.query_map([], |row| row.get::<_, String>(1))
        .expect("query")
        .collect::<Result<Vec<_>, _>>()
        .expect("collect")
}

fn audit_rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM orch_audit", [], |row| row.get(0)).expect("count")
}

/// Creates a database that has migrations 1 to 3 applied (the P2 state) and one session row, as a P2 build wrote it.
fn p2_database_with_session(path: &Path) {
    let conn = raw(path);
    conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);").expect("bookkeeping");
    for (version, sql) in [(1, M1), (2, M2), (3, M3)] {
        conn.execute_batch(sql).expect("apply migration");
        conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [version]).expect("record");
    }
    conn.execute(
        "INSERT INTO sessions (id, agent_id, title, cwd, state, state_kind, created_at_ms, updated_at_ms)
         VALUES ('s1', 'agent', 'Title', '/tmp/work', '{\"state\":\"idle\"}', 'idle', 1000, 1000)",
        [],
    )
    .expect("insert session");
}

/// Test 1: a fresh database has every orchestration table and the two new session columns.
#[test]
fn fresh_database_has_orchestration_tables_and_session_columns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let conn = raw(&path);

    for table in ["delegations", "tasks", "task_runs", "orch_audit", "orch_halt"] {
        assert!(!columns(&conn, table).is_empty(), "missing table {table}");
    }
    let session_cols = columns(&conn, "sessions");
    assert!(session_cols.iter().any(|c| c == "parent_session_id"));
    assert!(session_cols.iter().any(|c| c == "origin"));
}

/// Test 2: the first audit row gets seq 1, the second seq 2.
#[test]
fn record_returns_increasing_sequence_numbers() {
    let store = Store::open_in_memory().expect("open");
    let audit = store.orch_audit();
    let first = audit.record(user(), AuditAction::Created, "task-1", &json!({})).expect("first");
    let second = audit.record(user(), AuditAction::Asked, "task-1", &json!({"n": 1})).expect("second");
    assert_eq!(first, 1);
    assert_eq!(second, 2);
}

/// Test 3: an UPDATE on the audit log is refused.
#[test]
fn update_on_audit_log_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let store = Store::open(&path).expect("open");
    store.orch_audit().record(user(), AuditAction::Created, "task-1", &json!({})).expect("record");
    let err = raw(&path).execute("UPDATE orch_audit SET action = 'x'", []).expect_err("update must fail");
    assert!(err.to_string().contains("append-only"), "unexpected error: {err}");
}

/// Test 4: a DELETE on the audit log is refused.
#[test]
fn delete_on_audit_log_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let store = Store::open(&path).expect("open");
    store.orch_audit().record(user(), AuditAction::Created, "task-1", &json!({})).expect("record");
    let err = raw(&path).execute("DELETE FROM orch_audit", []).expect_err("delete must fail");
    assert!(err.to_string().contains("append-only"), "unexpected error: {err}");
}

/// Test 5: a payload with a `prompt` key is rejected and nothing is written.
#[test]
fn payload_with_forbidden_key_is_rejected_and_not_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let store = Store::open(&path).expect("open");
    let result = store.orch_audit().record(user(), AuditAction::Delegated, "d-1", &json!({"prompt": "hi"}));
    assert!(matches!(result, Err(StoreError::Rejected(_))), "got {result:?}");
    assert_eq!(audit_rows(&raw(&path)), 0);
}

/// Test 6: the halt row accepts only id 1.
#[test]
fn halt_row_rejects_any_id_but_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let _store = Store::open(&path).expect("open");
    let err = raw(&path)
        .execute("INSERT INTO orch_halt (id, engaged, by, at) VALUES (2, 1, 'user-1', 1)", [])
        .expect_err("id 2 must fail the CHECK");
    assert!(err.to_string().contains("CHECK"), "unexpected error: {err}");
}

/// Test 7: a session written before migration 4 reads back with origin `user` and no parent.
#[test]
fn existing_session_defaults_to_user_origin() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    p2_database_with_session(&path);
    let store = Store::open(&path).expect("upgrade");
    let origin = store.session_origin(&SessionId::new("s1")).expect("origin");
    assert_eq!(origin.origin, "user");
    assert_eq!(origin.parent, None);
}

/// Test 8: running the migrations again on an up-to-date database is a no-op.
#[test]
fn second_open_is_a_no_op() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    p2_database_with_session(&path);
    let _first = Store::open(&path).expect("first upgrade");
    let _second = Store::open(&path).expect("second open must not fail");
    let version: i64 = raw(&path)
        .query_row("SELECT MAX(version) FROM schema_version", [], |row| row.get(0))
        .expect("version");
    assert_eq!(version, 13);
}

/// The halt row round-trips, and a later save replaces the earlier one.
#[test]
fn halt_round_trips_and_later_save_replaces_it() {
    let store = Store::open_in_memory().expect("open");
    assert!(store.orch().load_halt().expect("load").is_none());
    store.orch().save_halt(true, &UserId::new("user-1")).expect("engage");
    store.orch().save_halt(false, &UserId::new("user-2")).expect("release");
    let halt = store.orch().load_halt().expect("load").expect("some");
    assert!(!halt.engaged);
    assert_eq!(halt.by, UserId::new("user-2"));
}

/// Session origin can be set and read back, and an unknown origin is refused.
#[test]
fn session_origin_round_trips_and_rejects_unknown_kinds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    p2_database_with_session(&path);
    let store = Store::open(&path).expect("open");
    let id = SessionId::new("s1");
    let parent = SessionId::new("parent-1");
    assert!(matches!(store.set_session_origin(&id, None, "robot"), Err(StoreError::Rejected(_))));
    store.set_session_origin(&id, Some(&parent), "agent").expect("set");
    let origin = store.session_origin(&id).expect("read");
    assert_eq!(origin.origin, "agent");
    assert_eq!(origin.parent, Some(parent));
}
