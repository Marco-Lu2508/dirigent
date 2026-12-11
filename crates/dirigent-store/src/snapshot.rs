//! Consistent database snapshots: `VACUUM INTO` copies used by backups, pre-restore and pre-migration safety, and
//! read-only verification of a database file (integrity check, schema version, one real read query).
//!
//! A snapshot taken with `VACUUM INTO` is a single consistent file: committed WAL content is included and no
//! `-wal`/`-shm` sidecars are needed to open it. Every snapshot taken here reports the schema version it carries
//! and the SHA-256 of its bytes, so callers can record both in a manifest next to the snapshot.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::error::StoreError;
use crate::migrations;
use crate::store::Store;

/// What a snapshot file holds: its schema version, size and content hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotInfo {
    /// Highest recorded schema version inside the snapshot (0 for a database without migrations applied).
    pub schema_version: i64,
    /// Size of the snapshot file in bytes.
    pub bytes: u64,
    /// Lowercase hex SHA-256 of the snapshot file.
    pub sha256: String,
    /// Path of the written snapshot file.
    pub path: PathBuf,
}

/// Current time as milliseconds since the Unix epoch (0 before the epoch, which cannot happen on a real clock).
#[must_use]
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The recorded schema version of an open connection, or 0 when no migration table or row exists.
fn recorded_version(conn: &Connection) -> Result<i64, StoreError> {
    let table = conn
        .prepare_cached(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_version'",
        )?
        .exists([])?;
    if !table {
        return Ok(0);
    }
    let version = conn
        .prepare_cached("SELECT MAX(version) FROM schema_version")?
        .query_row([], |row| row.get::<_, Option<i64>>(0))
        .optional()?
        .flatten();
    Ok(version.unwrap_or(0))
}

impl Store {
    /// Writes a consistent snapshot of this store's database to `dest` with `VACUUM INTO` and reports what it holds.
    /// `dest` is replaced when it already exists; its parent directory is created when missing.
    ///
    /// # Errors
    ///
    /// [`StoreError::Snapshot`] when the snapshot cannot be written, [`StoreError::Poisoned`] when the store's lock
    /// was poisoned by an earlier panic.
    pub fn snapshot_to(&self, dest: &Path) -> Result<SnapshotInfo, StoreError> {
        let conn = self.conn()?;
        vacuum_into(&conn, dest)
    }

    /// The schema version this store's database is recorded at.
    ///
    /// # Errors
    ///
    /// Fails when the database cannot be read.
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        recorded_version(&*self.conn()?)
    }
}

/// Writes a consistent snapshot of the database at `source` to `dest` and reports what it holds. The source is
/// opened read-write (with a busy timeout) only to run `VACUUM INTO`; nothing is migrated or changed in it, so it
/// is safe to call on the live database file while a server holds it open.
pub fn snapshot_database(source: &Path, dest: &Path) -> Result<SnapshotInfo, StoreError> {
    if !source.is_file() {
        return Err(StoreError::Snapshot("source database does not exist".to_owned()));
    }
    let conn = Connection::open(source)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    vacuum_into(&conn, dest)
}

/// Runs `VACUUM INTO` from `conn` to `dest` and hashes the result.
fn vacuum_into(conn: &Connection, dest: &Path) -> Result<SnapshotInfo, StoreError> {
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| StoreError::Snapshot(format!("cannot create snapshot directory: {err}")))?;
    }
    // VACUUM INTO refuses an existing target; a stale file at dest is replaced by the fresh snapshot.
    match fs::remove_file(dest) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(StoreError::Snapshot(format!("cannot replace old snapshot: {err}"))),
    }
    let target = dest.display().to_string().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{target}'"))
        .map_err(|err| StoreError::Snapshot(format!("VACUUM INTO failed: {err}")))?;
    let bytes =
        fs::metadata(dest).map_err(|err| StoreError::Snapshot(format!("cannot stat snapshot: {err}")))?.len();
    if bytes == 0 {
        return Err(StoreError::Snapshot("snapshot is empty".to_owned()));
    }
    Ok(SnapshotInfo {
        schema_version: recorded_version(conn)?,
        bytes,
        sha256: sha256_file(dest)?,
        path: dest.to_path_buf(),
    })
}

/// Lowercase hex SHA-256 of a file, read in chunks.
fn sha256_file(path: &Path) -> Result<String, StoreError> {
    let mut file = fs::File::open(path)
        .map_err(|err| StoreError::Snapshot(format!("cannot open snapshot for hashing: {err}")))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|err| StoreError::Snapshot(format!("cannot read snapshot for hashing: {err}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

/// Lowercase hex of `bytes`.
fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        // INVARIANT: writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Opens the database at `path` read-only and verifies it for real: `PRAGMA integrity_check` must report `ok`, the
/// recorded schema version must not be newer than this build supports, and one read query runs against the
/// `sessions` table. Returns the recorded schema version.
///
/// Nothing is migrated or written: the file is opened without write access. This is the probe behind the update
/// health check and behind verified restores.
///
/// # Errors
///
/// [`StoreError::Snapshot`] when the integrity check reports corruption, [`StoreError::SchemaTooNew`] for a newer
/// schema, and the SQLite error when the file cannot be opened or queried at all.
pub fn verify_database(path: &Path) -> Result<i64, StoreError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    let problems: Vec<String> = {
        let mut stmt = conn.prepare_cached("PRAGMA integrity_check")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut found = Vec::new();
        for row in rows {
            match row {
                Ok(line) if line == "ok" => {}
                Ok(line) => found.push(line),
                Err(err) => return Err(StoreError::from(err)),
            }
        }
        found
    };
    if !problems.is_empty() {
        return Err(StoreError::Snapshot(format!(
            "integrity_check reported {} problem(s), first: {}",
            problems.len(),
            problems.first().map_or_else(String::new, String::clone)
        )));
    }
    let version = recorded_version(&conn)?;
    if version > migrations::latest_version() {
        return Err(StoreError::SchemaTooNew { found: version, supported: migrations::latest_version() });
    }
    // One real read query, so a database that cannot serve the app fails here instead of at startup.
    conn.prepare_cached("SELECT COUNT(*) FROM sessions")?.query_row([], |row| row.get::<_, i64>(0))?;
    Ok(version)
}

/// Takes the pre-migration safety snapshot of the database behind `conn` and writes its manifest sidecar next to
/// the snapshot. Called by the migration runner before the first pending migration touches an existing database.
/// The snapshot keeps the pre-migration schema version, so an older binary can be pointed at it after a rollback.
///
/// # Errors
///
/// [`StoreError::Snapshot`] when the snapshot or its manifest cannot be written. The caller must not migrate
/// without this safety net.
pub(crate) fn pre_migration_snapshot(conn: &Connection, from: i64, to: i64) -> Result<PathBuf, StoreError> {
    let source = conn.path().ok_or_else(|| StoreError::Snapshot("database has no file path".to_owned()))?;
    let source = Path::new(source);
    let file_name = source
        .file_name()
        .map_or_else(|| "dirigent.sqlite3".to_owned(), |n| n.to_string_lossy().into_owned());
    let dir = source.parent().map_or_else(|| Path::new("."), Path::new);
    let stamp = now_unix_ms();
    let dest = dir.join(format!("{file_name}.pre-migration-v{from}-to-v{to}-{stamp}.sqlite3"));
    let info = vacuum_into(conn, &dest)?;
    let manifest = serde_json::json!({
        "kind": "pre-migration-snapshot",
        "created_unix_ms": stamp,
        "schema_version_from": from,
        "schema_version_to": to,
        "file": dest.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        "bytes": info.bytes,
        "sha256": info.sha256,
    });
    let sidecar = PathBuf::from(format!("{}.manifest.json", dest.display()));
    let body = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| StoreError::Snapshot(format!("cannot serialise snapshot manifest: {err}")))?;
    fs::write(&sidecar, body)
        .map_err(|err| StoreError::Snapshot(format!("cannot write snapshot manifest: {err}")))?;
    Ok(dest)
}
