//! Schema migrations, embedded at compile time from the `migrations/` directory.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::error::StoreError;

/// Migrations in application order, as `(version, SQL)`. Every file in `migrations/` appears here exactly once.
const MIGRATIONS: &[(i64, &str)] = &[
    (1, include_str!("../migrations/0001_initial.sql")),
    (2, include_str!("../migrations/0002_conversation.sql")),
    (3, include_str!("../migrations/0003_catalog.sql")),
    (4, include_str!("../migrations/0004_chat.sql")),
    (5, include_str!("../migrations/0005_orch.sql")),
    (6, include_str!("../migrations/0006_sched.sql")),
    (7, include_str!("../migrations/0007_usage.sql")),
    (8, include_str!("../migrations/0008_forge.sql")),
    (9, include_str!("../migrations/0009_personal.sql")),
    (10, include_str!("../migrations/0010_canvas.sql")),
    (11, include_str!("../migrations/0011_push.sql")),
    (12, include_str!("../migrations/0012_task_prompt.sql")),
    (13, include_str!("../migrations/0013_sched_run_session.sql")),
    (14, include_str!("../migrations/0014_session_sandbox.sql")),
];

/// Bookkeeping table: one row per applied migration.
const SCHEMA_VERSION_TABLE: &str = "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY)";

/// Newest schema version this build knows.
#[must_use]
pub(crate) fn latest_version() -> i64 {
    MIGRATIONS.last().map_or(0, |&(version, _)| version)
}

/// Applies every migration newer than the database's recorded version, each in its own transaction.
///
/// The version is read again inside each transaction, so two processes opening the same file cannot apply a
/// migration twice.
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA_VERSION_TABLE)?;
    let found = current_version(conn)?;
    if found > latest_version() {
        return Err(StoreError::SchemaTooNew { found, supported: latest_version() });
    }
    // Safety net for every real upgrade: snapshot the database (with a manifest sidecar) before the first pending
    // migration touches it. A missing safety net aborts the open instead of migrating unrecoverably. Fresh
    // databases (version 0) have nothing to lose and stay snapshot-free.
    if found > 0 && found < latest_version() && conn.path().is_some() {
        crate::snapshot::pre_migration_snapshot(conn, found, latest_version())?;
    }
    for &(version, sql) in MIGRATIONS {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if current_version(&tx)? >= version {
            continue;
        }
        tx.execute_batch(sql)?;
        tx.execute("INSERT INTO schema_version (version) VALUES (?1)", [version])?;
        tx.commit()?;
    }
    Ok(())
}

/// Highest applied migration version, or 0 for a fresh database.
fn current_version(conn: &Connection) -> Result<i64, StoreError> {
    let version = conn
        .prepare_cached("SELECT MAX(version) FROM schema_version")?
        .query_row([], |row| row.get::<_, Option<i64>>(0))
        .optional()?
        .flatten();
    Ok(version.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_contiguous_from_one() {
        for (index, &(version, _)) in MIGRATIONS.iter().enumerate() {
            assert_eq!(i64::try_from(index + 1).unwrap_or(-1), version);
        }
        assert_eq!(latest_version(), i64::try_from(MIGRATIONS.len()).unwrap_or(-1));
    }
}
