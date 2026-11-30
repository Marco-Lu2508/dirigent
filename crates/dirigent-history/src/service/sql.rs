//! The few catalog statements the service needs that the catalog's own API does not offer: counts for the
//! status, the revision bump for changes that are not a refresh, and the link to a Dirigent session.

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::HistoryError;

fn connect(file: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(file)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

fn failure(file: &Path, err: &rusqlite::Error) -> HistoryError {
    HistoryError::Unsupported { path: file.to_path_buf(), message: format!("history catalog: {err}") }
}

/// Sessions, sessions the index lacks, and unreadable locations.
pub(super) fn counts(file: &Path) -> Option<(u64, u64, u64)> {
    let conn = connect(file).ok()?;
    let count = |sql: &str| -> Option<u64> {
        let value: i64 = conn.query_row(sql, [], |row| row.get(0)).ok()?;
        Some(u64::try_from(value).unwrap_or(0))
    };
    Some((
        count("SELECT count(*) FROM history_session")?,
        count("SELECT count(*) FROM history_session WHERE indexed_len IS NULL")?,
        count("SELECT count(*) FROM history_stamp WHERE state = 'failed'")?,
    ))
}

/// Raises the catalog revision by one: the index changed, or something else a client lists did.
pub(super) fn bump_revision(file: &Path) -> Result<(), HistoryError> {
    connect(file)
        .and_then(|conn| {
            conn.execute(
                "INSERT INTO history_meta (key, value) VALUES ('revision', '1')
                 ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
                [],
            )
        })
        .map(drop)
        .map_err(|err| failure(file, &err))
}

/// Links the session `key` to the Dirigent session that drove it. `false` when the catalog has no such session.
pub(super) fn set_link(file: &Path, key: &str, dirigent_session: &str) -> Result<bool, HistoryError> {
    connect(file)
        .and_then(|conn| {
            conn.execute(
                "UPDATE history_session SET dirigent_session = ?2 WHERE key = ?1",
                [key, dirigent_session],
            )
        })
        .map(|changed| changed > 0)
        .map_err(|err| failure(file, &err))
}
