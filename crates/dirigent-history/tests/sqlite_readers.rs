//! Acceptance tests of the shared read-only SQLite helper (H1): WAL reads from a read-only directory, missing
//! tables, and the WAL-aware stamp. Databases are built at test time in a temporary directory.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use dirigent_history::sqlite::{columns, database_stamp, open_read_only, wal_path};
use rusqlite::Connection;

/// Creates a WAL-mode database with one table of `rows` rows. The returned writer stays open, so its `-wal` and
/// `-shm` files remain next to the database, as they do while an agent is running.
fn wal_database(path: &Path, rows: u32) -> Connection {
    let writer = Connection::open(path).unwrap();
    writer.pragma_update(None, "journal_mode", "WAL").unwrap();
    writer.execute_batch("CREATE TABLE session (id TEXT PRIMARY KEY, title TEXT);").unwrap();
    for n in 0..rows {
        writer
            .execute(
                "INSERT INTO session (id, title) VALUES (?1, ?2)",
                (format!("s{n}"), format!("title {n}")),
            )
            .unwrap();
    }
    writer
}

/// A fresh temporary directory; the guard keeps it alive.
fn scratch() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    (dir, path)
}

fn set_dir_mode(dir: &Path, mode: u32) {
    fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
}

/// Test 1: a WAL database in a read-only directory opens and reads.
#[test]
fn a_wal_database_in_a_read_only_directory_opens_and_reads() {
    let (guard, path) = scratch();
    let writer = wal_database(&path, 3);
    // Checkpoint so the rows are in the main file: the immutable fallback reads only that file.
    writer.pragma_update(None, "wal_checkpoint", "PASSIVE").unwrap();
    assert!(wal_path(&path).exists(), "the scenario needs a live -wal file");

    set_dir_mode(guard.path(), 0o555);
    let result = open_read_only(&path);
    set_dir_mode(guard.path(), 0o755);

    let conn = result.expect("read-only directory must still open through the fallback");
    let count: i64 = conn.query_row("SELECT count(*) FROM session", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 3);
    drop(writer);
}

/// Test 2: a missing table yields `None` columns; an existing one lists its columns.
#[test]
fn a_missing_table_yields_none_columns() {
    let (_guard, path) = scratch();
    let writer = wal_database(&path, 1);
    drop(writer);

    let conn = open_read_only(&path).unwrap();
    assert!(columns(&conn, "message").is_none());
    let session = columns(&conn, "session").expect("session exists");
    assert!(session.contains("id") && session.contains("title"));
    assert_eq!(session.len(), 2);
}

/// Test 3: the stamp changes when only the `-wal` file grows.
#[test]
fn the_stamp_changes_when_only_the_wal_grows() {
    let (_guard, path) = scratch();
    let writer = wal_database(&path, 1);
    let before = database_stamp(&path).expect("database exists");
    let wal_before = fs::metadata(wal_path(&path)).unwrap().len();

    for n in 0..50 {
        writer
            .execute("INSERT INTO session (id, title) VALUES (?1, ?2)", (format!("x{n}"), "more text"))
            .unwrap();
    }
    let wal_after = fs::metadata(wal_path(&path)).unwrap().len();
    assert!(wal_after > wal_before, "inserts must grow the -wal file without a checkpoint");

    let after = database_stamp(&path).expect("database exists");
    assert!(after.len > before.len, "stamp length must include the -wal growth");
    assert_ne!(after, before);
    drop(writer);
}

/// Opening a path that does not exist is a `NotFound` error, never a created file.
#[test]
fn a_missing_database_is_not_created() {
    let (_guard, path) = scratch();
    assert!(open_read_only(&path).is_err());
    assert!(!path.exists());
    assert!(database_stamp(&path).is_none());
}
