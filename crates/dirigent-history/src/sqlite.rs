//! Read-only access to SQLite databases that another agent owns and may be writing to.
//!
//! Every connection opens the file with `mode=ro`, sets `query_only`, and waits up to [`BUSY_TIMEOUT`] on a
//! database lock. A read-only mount of a WAL database cannot create its `-shm` file, so when the first open or
//! probe read fails, the open is retried once with `immutable=1`. That mode reads the main file alone: it works
//! on a read-only mount but can miss the newest writes, which is logged.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::HistoryError;
use crate::meta::SourceStamp;
use crate::scan::system_time_ms;

/// How long a read waits for another process's lock before failing with `SQLITE_BUSY`.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

/// Opens `path` read-only and checks that its schema can be read.
///
/// A missing file is [`HistoryError::NotFound`]. Any other failure is an [`HistoryError::Io`] naming the path.
/// The connection never writes, never creates `-wal` or `-shm` files, and holds no transaction between queries.
pub fn open_read_only(path: &Path) -> Result<Connection, HistoryError> {
    if !path.is_file() {
        return Err(HistoryError::io(path, std::io::Error::from(std::io::ErrorKind::NotFound)));
    }
    match open_with(path, false) {
        Ok(conn) => Ok(conn),
        Err(first) => {
            tracing::warn!(
                path = %path.display(),
                error = %first,
                "read-only open failed; retrying with immutable=1, data may be stale"
            );
            open_with(path, true)
        }
    }
}

/// Opens with the given URI mode and probes the schema, so a failing open or first read is reported here.
fn open_with(path: &Path, immutable: bool) -> Result<Connection, HistoryError> {
    let flags =
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn =
        Connection::open_with_flags(uri_for(path, immutable), flags).map_err(|err| db_error(path, &err))?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(|err| db_error(path, &err))?;
    conn.pragma_update(None, "query_only", true).map_err(|err| db_error(path, &err))?;
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get::<_, i64>(0))
        .map_err(|err| db_error(path, &err))?;
    Ok(conn)
}

/// A `file:` URI with every byte outside a safe set percent-encoded, so `?`, `#` and `%` in a path stay literal.
fn uri_for(path: &Path, immutable: bool) -> String {
    let mut uri = String::from("file:");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            let _ = write!(uri, "%{byte:02X}");
        }
    }
    uri.push_str(if immutable { "?mode=ro&immutable=1" } else { "?mode=ro" });
    uri
}

fn db_error(path: &Path, err: &rusqlite::Error) -> HistoryError {
    HistoryError::io(path, std::io::Error::other(err.to_string()))
}

/// The column names of `table`, or `None` when the table does not exist (an older or newer agent version).
///
/// A query error is logged and also reads as `None`, so a locked or damaged table is treated as absent rather
/// than failing the scan.
#[must_use]
pub fn columns(conn: &Connection, table: &str) -> Option<HashSet<String>> {
    match read_columns(conn, table) {
        Ok(columns) => columns,
        Err(err) => {
            tracing::warn!(table, error = %err, "cannot read table columns");
            None
        }
    }
}

fn read_columns(conn: &Connection, table: &str) -> rusqlite::Result<Option<HashSet<String>>> {
    let exists = conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1 COLLATE NOCASE",
        [table],
        |row| row.get::<_, i64>(0),
    );
    match exists {
        Ok(_) => {}
        Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
        Err(err) => return Err(err),
    }
    let mut statement = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let names = statement.query_map([table], |row| row.get::<_, String>(0))?;
    names.collect::<rusqlite::Result<HashSet<_>>>().map(Some)
}

/// The stamp of a database and its `-wal` file: lengths summed and the newest modification time.
///
/// In WAL mode, committed writes grow only the `-wal` file until a checkpoint, so the main file alone would not
/// change. `None` when the main file does not exist.
#[must_use]
pub fn database_stamp(path: &Path) -> Option<SourceStamp> {
    let main = std::fs::metadata(path).ok()?;
    let wal = std::fs::metadata(wal_path(path)).ok();
    let len = main.len() + wal.as_ref().map_or(0, std::fs::Metadata::len);
    let modified_ms = [Some(&main), wal.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|metadata| metadata.modified().ok())
        .map(system_time_ms)
        .max()
        .unwrap_or(0);
    Some(SourceStamp { len, modified_ms })
}

/// The `-wal` file SQLite keeps next to `path`.
#[must_use]
pub fn wal_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push("-wal");
    PathBuf::from(name)
}
