//! The catalog's SQL schema and its migrations.

use rusqlite::{Connection, OptionalExtension};

/// Newest schema version this build knows. A catalog with a higher version was written by a newer build and is
/// recreated (it is derived data); a lower one is migrated step by step.
pub(super) const SCHEMA_VERSION: i64 = 1;

/// Migrations in application order, as `(version, SQL)`.
const MIGRATIONS: &[(i64, &str)] = &[(1, INITIAL)];

const INITIAL: &str = "
-- Small settings: schema version, revision counter, the id of the full-text index the sessions are indexed in.
CREATE TABLE history_meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

-- The format version each agent's source last read with; a change drops the agent's stamps and sessions.
CREATE TABLE history_source (
    agent_id       TEXT PRIMARY KEY,
    format_version INTEGER NOT NULL
) WITHOUT ROWID;

-- Every location seen in an agent's store with the stamp it had when it was read, whether it held a session,
-- nothing (`empty`) or could not be read (`failed`, with the reason). One query per agent gives `KnownStamps`.
CREATE TABLE history_stamp (
    agent_id    TEXT    NOT NULL,
    path        TEXT    NOT NULL,
    entry       TEXT,
    len         INTEGER NOT NULL,
    modified_ms INTEGER NOT NULL,
    state       TEXT    NOT NULL,
    error       TEXT
);
CREATE UNIQUE INDEX history_stamp_location ON history_stamp (agent_id, path, ifnull(entry, ''));

-- The directory a working directory belongs to, looked up once (see `project_root`).
CREATE TABLE history_cwd (
    cwd     TEXT PRIMARY KEY,
    project TEXT NOT NULL
) WITHOUT ROWID;

-- One row per session. `indexed_*` hold the stamp the full-text index was built from; NULL means \"index me\".
CREATE TABLE history_session (
    id                  INTEGER PRIMARY KEY,
    key                 TEXT    NOT NULL,
    agent_id            TEXT    NOT NULL,
    native_id           TEXT    NOT NULL,
    title               TEXT,
    cwd                 TEXT,
    git_branch          TEXT,
    models              TEXT    NOT NULL,
    created_at_ms       INTEGER NOT NULL,
    updated_at_ms       INTEGER NOT NULL,
    message_count       INTEGER NOT NULL,
    input_tokens        INTEGER NOT NULL,
    output_tokens       INTEGER NOT NULL,
    cache_read_tokens   INTEGER NOT NULL,
    cache_write_tokens  INTEGER NOT NULL,
    parent_key          TEXT,
    location_path       TEXT    NOT NULL,
    location_entry      TEXT,
    stamp_len           INTEGER NOT NULL,
    stamp_modified_ms   INTEGER NOT NULL,
    project             TEXT,
    indexed_len         INTEGER,
    indexed_modified_ms INTEGER,
    dirigent_session    TEXT
);
CREATE UNIQUE INDEX history_session_key ON history_session (key);
CREATE UNIQUE INDEX history_session_location ON history_session (agent_id, location_path, ifnull(location_entry, ''));
CREATE INDEX history_session_updated ON history_session (updated_at_ms DESC, key DESC);
CREATE INDEX history_session_agent ON history_session (agent_id, updated_at_ms DESC, key DESC);
CREATE INDEX history_session_project ON history_session (project, updated_at_ms DESC, key DESC);
CREATE INDEX history_session_pending ON history_session (updated_at_ms DESC) WHERE indexed_len IS NULL;

-- Sessions that left the catalog while the full-text index may still hold documents for them.
CREATE TABLE history_removed (
    key TEXT PRIMARY KEY
) WITHOUT ROWID;
";

/// How a catalog file relates to this build.
pub(super) enum Found {
    /// Created or migrated to the current schema.
    Ready,
    /// Written by a newer build: the caller recreates the file.
    TooNew,
}

/// Creates the schema in an empty database or applies the migrations a database lacks.
pub(super) fn migrate(conn: &mut Connection) -> rusqlite::Result<Found> {
    let existing = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'history_meta'", [], |_| {
            Ok(())
        })
        .optional()?
        .is_some();
    let mut version = if existing { stored_version(conn)? } else { 0 };
    if version > SCHEMA_VERSION {
        return Ok(Found::TooNew);
    }
    for &(target, sql) in MIGRATIONS {
        if version >= target {
            continue;
        }
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO history_meta (key, value) VALUES ('schema_version', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [target.to_string()],
        )?;
        tx.commit()?;
        version = target;
    }
    Ok(Found::Ready)
}

fn stored_version(conn: &Connection) -> rusqlite::Result<i64> {
    let text: Option<String> = conn
        .query_row("SELECT value FROM history_meta WHERE key = 'schema_version'", [], |row| row.get(0))
        .optional()?;
    Ok(text.and_then(|text| text.parse().ok()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_contiguous_and_current() {
        for (index, &(version, _)) in MIGRATIONS.iter().enumerate() {
            assert_eq!(i64::try_from(index + 1).unwrap(), version);
        }
        assert_eq!(MIGRATIONS.last().map(|&(version, _)| version), Some(SCHEMA_VERSION));
    }

    #[test]
    fn migrating_twice_changes_nothing_and_a_newer_schema_is_reported() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert!(matches!(migrate(&mut conn).unwrap(), Found::Ready));
        assert!(matches!(migrate(&mut conn).unwrap(), Found::Ready));
        conn.execute("UPDATE history_meta SET value = '99' WHERE key = 'schema_version'", []).unwrap();
        assert!(matches!(migrate(&mut conn).unwrap(), Found::TooNew));
    }
}
