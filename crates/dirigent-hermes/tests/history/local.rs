//! The local `state.db` reader of `dirigent-history` (HI-H16), checked against the fixture store and Hermes'
//! projection: reads never write (1), listing fields (2), damage gives partial results (5), reads succeed while
//! another connection holds a write transaction (6) and a 10,000-message session is read in time (8).

use std::path::Path;
use std::time::Instant;

use dirigent_history::sources::hermes::HermesSource;
use dirigent_history::{HistorySource, LoadedSession};
use dirigent_types::TranscriptItem;
use rusqlite::Connection;

use super::common::{db, home_copy, listing};

/// Loads one session of the store at `home` through the local reader.
pub fn load(home: &Path, id: &str) -> LoadedSession {
    let source = HermesSource::with_home(home);
    let entry = source
        .scan()
        .expect("scan")
        .into_iter()
        .find(|entry| entry.location.entry.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("{id} is listed"));
    source.load(&entry.location).expect("load")
}

fn read_all(home: &Path) -> Vec<LoadedSession> {
    let source = HermesSource::with_home(home);
    let entries = source.scan().expect("scan");
    entries.iter().map(|entry| source.load(&entry.location).expect("load")).collect()
}

fn wal_of(home: &Path) -> std::path::PathBuf {
    home.join("state.db-wal")
}

/// The content of the WAL; a missing file and an empty one both hold no frames (opening a WAL store creates it).
fn wal_bytes(home: &Path) -> Vec<u8> {
    std::fs::read(wal_of(home)).unwrap_or_default()
}

/// 1: reading never modifies the database or its WAL.
#[test]
fn reading_never_modifies_the_store() {
    let home = home_copy();
    let before = std::fs::read(db(home.path())).unwrap();
    let wal_before = wal_bytes(home.path());
    let sessions = read_all(home.path());
    assert_eq!(sessions.len(), 11);
    assert_eq!(std::fs::read(db(home.path())).unwrap(), before, "state.db changed");
    assert_eq!(wal_bytes(home.path()), wal_before, "the WAL changed");
}

/// 2: the local listing has every session with title, times, working directory, model and parent; the lineage
/// of the fixtures is stated by the generator and the parent of each derived session is found in the store.
#[test]
fn local_listing_matches_the_generator_listing() {
    let home = home_copy();
    let source = HermesSource::with_home(home.path());
    let scanned = source.scan().expect("scan");
    let expected = listing();
    assert_eq!(scanned.len(), expected.len());
    for entry in &expected {
        let id = entry["session_id"].as_str().unwrap();
        let meta = load(home.path(), id).meta;
        match entry["title"].as_str().filter(|title| !title.is_empty()) {
            Some(title) => assert_eq!(meta.title.as_deref(), Some(title), "{id}"),
            // A session without a stored title shows its first words instead.
            None => assert!(meta.title.as_deref().is_some_and(|t| !t.is_empty()), "{id}: derived title"),
        }
        assert_eq!(meta.cwd.as_deref(), entry["cwd"].as_str(), "{id}");
        assert_eq!(meta.models, [entry["model"].as_str().unwrap().to_owned()], "{id}");
        assert_eq!(
            meta.created_at_ms,
            (entry["started_at"].as_f64().unwrap() * 1000.0).round() as i64,
            "{id}"
        );
        assert_eq!(
            meta.updated_at_ms,
            (entry["last_active_at"].as_f64().unwrap() * 1000.0).round() as i64,
            "{id}"
        );
        let parent = meta.parent.as_ref().map(|key| key.native_id.as_str());
        assert_eq!(parent, entry["parent_id"].as_str(), "{id}: parent of a {} session", entry["lineage"]);
    }
}

/// 3 (local half): the local reader shows the live rows of one session. Where Hermes' projection differs (archived
/// rows and compaction handoffs, compression ancestors), the local transcript is the live tail of it.
#[test]
fn local_reader_shows_the_live_rows_only() {
    let home = home_copy();
    let child = load(home.path(), "20260101_040100_aaaa06");
    let texts: Vec<_> = child
        .transcript
        .items
        .iter()
        .filter_map(|item| {
            if let TranscriptItem::UserMessage { text, .. } = item { Some(text.as_str()) } else { None }
        })
        .collect();
    assert_eq!(texts, ["Child question"], "the parent's rows are not inlined");
}

fn damaged_copy(sql: &str) -> tempfile::TempDir {
    let home = home_copy();
    let conn = Connection::open(db(home.path())).expect("open copy");
    // The damage drops tables that other tables point at; the checks of the copy are not what is tested here.
    conn.execute_batch("PRAGMA foreign_keys = OFF;").expect("pragma");
    conn.execute_batch(sql).expect("damage");
    drop(conn);
    home
}

/// 5: unknown columns, a newer schema version, a missing table and malformed JSON give partial results.
#[test]
fn damaged_stores_give_partial_results_without_panics() {
    let unknown = damaged_copy(
        "ALTER TABLE messages ADD COLUMN future_column TEXT; ALTER TABLE sessions ADD COLUMN future_s INTEGER;",
    );
    assert_eq!(read_all(unknown.path()).len(), 11, "unknown columns are ignored");

    let newer = damaged_copy("UPDATE schema_version SET version = 99;");
    let all = read_all(newer.path());
    assert_eq!(all.len(), 11, "a newer schema still lists what parses");
    assert!(all.iter().any(|s| !s.transcript.items.is_empty()));

    let no_messages = damaged_copy("DROP TABLE messages;");
    let source = HermesSource::with_home(no_messages.path());
    let scanned = source.scan().expect("scan survives a missing table");
    assert!(scanned.is_empty(), "no messages: no session is listed");

    let no_sessions = damaged_copy("DROP TABLE sessions;");
    assert_eq!(HermesSource::with_home(no_sessions.path()).scan().expect("scan").len(), 0);

    let malformed = damaged_copy("UPDATE messages SET tool_calls = '{oops' WHERE tool_calls IS NOT NULL;");
    let all = read_all(malformed.path());
    assert_eq!(all.len(), 11);
    assert!(all.iter().map(|s| s.skipped_lines).sum::<u32>() >= 1, "malformed tool calls are counted");
    let plain = all.iter().find(|s| s.meta.key.native_id == "20260101_000000_aaaa01").expect("plain session");
    assert!(plain.transcript.items.iter().any(|i| matches!(i, TranscriptItem::AgentMessage { .. })));

    let garbage = home_copy();
    std::fs::write(db(garbage.path()), b"not a database at all").unwrap();
    let outcome = HermesSource::with_home(garbage.path()).scan();
    assert!(outcome.is_err() || outcome.is_ok_and(|entries| entries.is_empty()));
}

/// 6: reads succeed while another connection holds a write transaction, and show only committed rows.
#[test]
fn reads_succeed_while_another_connection_writes() {
    let home = home_copy();
    let writer = Connection::open(db(home.path())).expect("writer");
    writer.execute_batch("PRAGMA journal_mode=WAL;").expect("wal");
    writer.execute_batch("BEGIN IMMEDIATE;").expect("write lock");
    writer
        .execute(
            "INSERT INTO messages (session_id, role, content, timestamp, active) \
             VALUES ('20260101_000000_aaaa01', 'user', 'uncommitted words', 1767225999.0, 1)",
            [],
        )
        .expect("insert");
    let started = Instant::now();
    let sessions = read_all(home.path());
    assert_eq!(sessions.len(), 11);
    assert!(started.elapsed().as_secs() < 5, "the read did not wait for the writer");
    let plain = sessions.iter().find(|s| s.meta.key.native_id == "20260101_000000_aaaa01").unwrap();
    let said: String = format!("{:?}", plain.transcript.items);
    assert!(!said.contains("uncommitted words"), "an uncommitted row is not shown");
    writer.execute_batch("COMMIT;").expect("commit");
    let after = load(home.path(), "20260101_000000_aaaa01");
    assert!(
        format!("{:?}", after.transcript.items).contains("uncommitted words"),
        "the committed row is shown"
    );
}

/// 8 (local half): a session of 10,000 messages is read in under 500 ms in release mode.
#[test]
fn local_reader_reads_ten_thousand_messages_in_time() {
    let home = home_copy();
    let conn = Connection::open(db(home.path())).expect("open");
    conn.execute_batch("BEGIN;").unwrap();
    conn.execute("INSERT INTO sessions (id, source, started_at) VALUES ('big', 'acp', 1767225600.0)", [])
        .unwrap();
    {
        let mut insert = conn
            .prepare("INSERT INTO messages (session_id, role, content, timestamp, active) VALUES ('big', ?1, ?2, ?3, 1)")
            .unwrap();
        for n in 0..10_000_u32 {
            let role = if n % 2 == 0 { "user" } else { "assistant" };
            insert.execute((role, format!("message {n}"), 1_767_225_600.0 + f64::from(n))).unwrap();
        }
    }
    conn.execute_batch("COMMIT;").unwrap();
    drop(conn);
    let started = Instant::now();
    let loaded = load(home.path(), "big");
    let took = started.elapsed();
    assert_eq!(loaded.transcript.items.len(), 10_000);
    let limit = if cfg!(debug_assertions) { 10_000 } else { 500 };
    assert!(took.as_millis() < limit, "took {took:?}");
}
