//! Snapshot/verification and corruption isolation: a pre-migration snapshot appears before an upgrade, a corrupt
//! session row or event payload is skipped (and counted) instead of bricking lists and transcripts, and
//! `verify_database` really opens the file.
#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_store::{Store, StoreError, snapshot_database, verify_database};
use dirigent_types::{
    AgentId, MessageId, SessionEventKind, SessionId, SessionInfo, SessionState, TranscriptItem,
};
use rusqlite::Connection;

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("dirigent.sqlite3")
}

fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("raw connection");
    conn.pragma_update(None, "foreign_keys", true).expect("foreign keys");
    conn
}

fn session(id: &str, updated_at_ms: i64) -> SessionInfo {
    SessionInfo {
        id: SessionId::new(id),
        agent_id: AgentId::new("test-agent"),
        title: format!("Session {id}"),
        cwd: "/tmp/work".to_owned(),
        state: SessionState::Idle,
        created_at_ms: 1_000,
        updated_at_ms,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    }
}

fn pre_migration_files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .expect("dir")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().expect("name").to_string_lossy();
            name.contains(".pre-migration-") && name.ends_with(".sqlite3")
        })
        .collect();
    found.sort();
    found
}

#[test]
fn upgrade_takes_a_timestamped_pre_migration_snapshot_with_manifest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    {
        let store = Store::open(&path).expect("open v12");
        store.set_setting("marker", &serde_json::json!("before-upgrade")).expect("setting");
    }
    assert!(pre_migration_files(dir.path()).is_empty(), "a fresh/current database needs no snapshot");

    // Roll the file back to schema 11 the way an older build would have left it.
    let conn = raw(&path);
    conn.execute("DELETE FROM schema_version WHERE version >= 12", []).expect("downgrade record");
    conn.execute("ALTER TABLE tasks DROP COLUMN prompt", []).expect("downgrade schema");
    conn.execute("ALTER TABLE sched_runs DROP COLUMN session_id", []).expect("downgrade schema");
    conn.execute("ALTER TABLE sessions DROP COLUMN sandbox", []).expect("downgrade schema");
    drop(conn);

    let store = Store::open(&path).expect("reopen upgrades to latest");
    assert_eq!(store.schema_version().expect("version"), 14);
    drop(store);

    let snapshots = pre_migration_files(dir.path());
    assert_eq!(snapshots.len(), 1, "exactly one pre-migration snapshot: {snapshots:?}");
    let snapshot = &snapshots[0];
    let name = snapshot.file_name().expect("name").to_string_lossy().into_owned();
    assert!(name.contains("pre-migration-v11-to-v14-"), "snapshot name carries from/to versions: {name}");

    let sidecar = PathBuf::from(format!("{}.manifest.json", snapshot.display()));
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&sidecar).expect("sidecar")).expect("sidecar json");
    assert_eq!(manifest["kind"], "pre-migration-snapshot");
    assert_eq!(manifest["schema_version_from"], 11);
    assert_eq!(manifest["schema_version_to"], 14);
    assert_eq!(manifest["file"], name);
    assert_eq!(manifest["sha256"].as_str().expect("hash").len(), 64);

    // The snapshot still carries schema 11 and the pre-upgrade row: an old binary can be pointed at it.
    assert_eq!(verify_database(snapshot).expect("verify snapshot"), 11);
    let old = Store::open_in_memory().expect("in-memory sanity");
    drop(old);
    let conn = raw(snapshot);
    let marker: String = conn
        .query_row("SELECT value FROM settings WHERE key = 'marker'", [], |row| row.get(0))
        .expect("marker row");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&marker).expect("marker json"),
        serde_json::json!("before-upgrade")
    );

    // Reopening the now-current database must not snapshot again.
    let _store = Store::open(&path).expect("reopen current");
    assert_eq!(pre_migration_files(dir.path()).len(), 1, "no snapshot without a pending migration");
}

#[test]
fn verify_database_really_opens_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    {
        let store = Store::open(&path).expect("open");
        assert_eq!(store.schema_version().expect("version"), 14);
    }
    assert_eq!(verify_database(&path).expect("healthy"), 14);

    let garbage = dir.path().join("garbage.sqlite3");
    fs::write(&garbage, b"this is not a sqlite database at all").expect("garbage");
    assert!(verify_database(&garbage).is_err(), "garbage must fail verification");

    let conn = raw(&path);
    conn.execute("INSERT INTO schema_version (version) VALUES (15)", []).expect("simulate v13");
    drop(conn);
    match verify_database(&path) {
        Err(StoreError::SchemaTooNew { found: 15, supported: 14 }) => {}
        other => panic!("expected SchemaTooNew, got {other:?}"),
    }
    // The refusal carries the recovery instruction, not a cryptic code.
    let message = StoreError::SchemaTooNew { found: 15, supported: 14 }.to_string();
    assert!(message.contains("pre-migration"), "recovery hint missing: {message}");
    assert!(message.contains("newer Dirigent build"), "recovery hint missing: {message}");
}

#[test]
fn snapshot_database_copies_rows_consistently() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let dest = dir.path().join("copy.sqlite3");
    {
        let store = Store::open(&path).expect("open");
        store.insert_session(&session("s1", 5)).expect("session");
        let info = store.snapshot_to(&dest).expect("snapshot via store");
        assert_eq!(info.schema_version, 14);
        assert_eq!(info.sha256.len(), 64);
        assert!(info.bytes > 0);
    }
    let copy = Store::open(&dest).expect("open copy");
    assert_eq!(copy.list_sessions().expect("sessions").len(), 1);

    let info2 = snapshot_database(&path, &dest).expect("snapshot replaces existing dest");
    assert_eq!(info2.path, dest);
    assert!(snapshot_database(&dir.path().join("missing.sqlite3"), &dest).is_err(), "missing source refused");
}

#[test]
fn one_corrupt_session_row_does_not_brick_the_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let store = Store::open(&path).expect("open");
    store.insert_session(&session("good", 10)).expect("good");
    store.insert_session(&session("bad", 20)).expect("bad");
    drop(store);

    let conn = raw(&path);
    conn.execute("UPDATE sessions SET state = '{not json' WHERE id = 'bad'", []).expect("corrupt row");
    drop(conn);

    let store = Store::open(&path).expect("reopen");
    let (sessions, corrupt) = store.list_sessions_tolerant().expect("tolerant list");
    assert_eq!(sessions.len(), 1, "the good session survives");
    assert_eq!(sessions[0].id.as_str(), "good");
    assert_eq!(corrupt, 1, "the corrupt row is counted, not silently dropped");
    assert_eq!(store.list_sessions().expect("plain list").len(), 1, "plain list is equally tolerant");
    // The strict single-row read still reports the damage for that one session.
    assert!(store.get_session(&SessionId::new("bad")).is_err());
    assert!(store.get_session(&SessionId::new("good")).expect("good row").is_some());
}

#[test]
fn one_corrupt_event_payload_does_not_brick_transcripts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let store = Store::open(&path).expect("open");
    let good = SessionId::new("good");
    let bad = SessionId::new("bad");
    store.insert_session(&session("good", 10)).expect("good");
    store.insert_session(&session("bad", 20)).expect("bad");
    let events = vec![
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new("m1"),
            text: "hello".to_owned(),
            attachments: Vec::new(),
        }),
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new("m2"),
            text: "world".to_owned(),
            attachments: Vec::new(),
        }),
    ];
    store.append_events(&bad, &events).expect("append bad");
    store.append_events(&good, &events).expect("append good");
    drop(store);

    let conn = raw(&path);
    conn.execute("UPDATE events SET payload = '{broken' WHERE session_id = 'bad' AND seq = 0", [])
        .expect("corrupt payload");
    drop(conn);

    let store = Store::open(&path).expect("reopen");
    // The other session is untouched.
    let (good_events, good_corrupt) = store.load_events_tolerant(&good).expect("good events");
    assert_eq!(good_events.len(), 2);
    assert_eq!(good_corrupt, 0);
    // The damaged session keeps its remaining payload; the strict read still flags it.
    let (bad_events, bad_corrupt) = store.load_events_tolerant(&bad).expect("bad events");
    assert_eq!(bad_events.len(), 1, "the intact payload survives");
    assert_eq!(bad_corrupt, 1, "the corrupt payload is counted");
    assert!(store.load_events(&bad).is_err(), "strict load_events still refuses corrupt payloads");
    let (transcript, skipped) = store.load_transcript_tolerant(&bad).expect("transcript");
    assert_eq!(skipped, 1);
    let texts: Vec<String> = transcript
        .items
        .iter()
        .filter_map(|item| match item {
            TranscriptItem::UserMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["world".to_owned()]);
    assert!(store.load_transcript(&bad).is_ok(), "plain transcript read no longer bricks on one payload");
}
