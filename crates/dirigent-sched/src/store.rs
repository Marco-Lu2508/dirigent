//! Automation store: lease claims and the interrupted sweep, on the `dirigent-store` database file.
//!
//! Each call opens its own SQLite connection on the blocking pool, so two claimers race through SQLite's locks, not
//! through a shared mutex. The unique key `(automation_id, fire_at_utc)` on `sched_runs` is the claim (D4): a fire
//! whose insert is ignored by that key returns no fire.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use dirigent_store::StoreError;
use rusqlite::{Connection, TransactionBehavior, params};

use crate::{SchedError, cron};

/// How long a statement waits for a lock held by another connection before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// A fire claimed by [`AutomationStore::claim_due`]: its run row is `running` and leased to the claiming owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fire {
    /// Identifier of the new run row.
    pub run_id: String,
    /// The automation that fires.
    pub automation_id: String,
    /// The scheduled instant the fire belongs to (the automation's `next_run_utc` before the claim).
    pub fire_at: DateTime<Utc>,
}

/// Lease claims and the interrupted sweep of automations, on the database at one path.
#[derive(Debug, Clone)]
pub struct AutomationStore {
    path: PathBuf,
}

impl AutomationStore {
    /// Opens the database at `path`, applying pending migrations through [`dirigent_store::Store::open`].
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be opened or migrated.
    pub fn open(path: &Path) -> Result<Self, SchedError> {
        dirigent_store::Store::open(path)?;
        Ok(Self { path: path.to_path_buf() })
    }

    /// Claims every enabled automation whose `next_run_utc` is at or before `now`.
    ///
    /// For each one, in a single transaction: inserts a `running` run row leased to `owner` until `now + lease`,
    /// advances `next_run_utc` to the next occurrence after the old value (or clears it for a one-shot), and returns
    /// the fire. If the run row already exists (another claimer won the unique key), no fire is returned.
    ///
    /// # Errors
    ///
    /// Fails if the database or a stored zone or cron expression is invalid, or the blocking task fails.
    pub async fn claim_due(
        &self,
        now: DateTime<Utc>,
        owner: &str,
        lease: Duration,
    ) -> Result<Vec<Fire>, SchedError> {
        let path = self.path.clone();
        let owner = owner.to_owned();
        blocking(move || claim_due_blocking(&path, now, &owner, lease)).await
    }

    /// Marks `running` runs whose lease ended at or before `now` as `interrupted`. Such runs are not rescheduled.
    ///
    /// Returns the number of runs marked.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written or the blocking task fails.
    pub async fn sweep_interrupted(&self, now: DateTime<Utc>) -> Result<usize, SchedError> {
        let path = self.path.clone();
        blocking(move || sweep_blocking(&path, now)).await
    }

    /// Path of the database file, for the runner's own statements on the same file.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// Runs a store call on the blocking pool.
async fn blocking<T, F>(work: F) -> Result<T, SchedError>
where
    F: FnOnce() -> Result<T, SchedError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| SchedError::Store(StoreError::Rejected(format!("background task failed: {err}"))))?
}

fn db(err: rusqlite::Error) -> SchedError {
    SchedError::Store(StoreError::Sqlite(err))
}

fn corrupt(what: &str) -> SchedError {
    SchedError::Store(StoreError::Rejected(format!("stored {what} is invalid")))
}

fn connect(path: &Path) -> Result<Connection, SchedError> {
    let conn = Connection::open(path).map_err(db)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(db)?;
    // WAL is stored in the database file and was set by `Store::open`; changing journal mode here would take a lock
    // that can fail with SQLITE_BUSY outside the busy handler, so only per-connection settings are applied.
    conn.pragma_update(None, "synchronous", "NORMAL").map_err(db)?;
    conn.pragma_update(None, "foreign_keys", true).map_err(db)?;
    Ok(conn)
}

/// Millisecond count of an instant, as stored in the `*_utc` columns.
fn millis(at: DateTime<Utc>) -> i64 {
    at.timestamp_millis()
}

fn claim_due_blocking(
    path: &Path,
    now: DateTime<Utc>,
    owner: &str,
    lease: Duration,
) -> Result<Vec<Fire>, SchedError> {
    let mut conn = connect(path)?;
    let now_ms = millis(now);
    let lease_ms = i64::try_from(lease.as_millis()).map_err(|_| corrupt("lease duration"))?;
    let lease_until = now_ms.saturating_add(lease_ms);

    let due: Vec<(String, String, Option<String>, i64)> = {
        let mut stmt = conn
            .prepare(
                "SELECT id, zone, cron, next_run_utc FROM automations \
                 WHERE enabled = 1 AND next_run_utc IS NOT NULL AND next_run_utc <= ?1 ORDER BY next_run_utc, id",
            )
            .map_err(db)?;
        let rows = stmt
            .query_map([now_ms], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
            .map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)?
    };

    let mut fires = Vec::new();
    for (automation_id, zone_name, cron_expr, fire_ms) in due {
        let fire_at = DateTime::from_timestamp_millis(fire_ms).ok_or_else(|| corrupt("next_run_utc"))?;
        let zone: Tz = zone_name.parse().map_err(|_| SchedError::InvalidZone(zone_name.clone()))?;
        let next_ms = match cron_expr {
            Some(expr) => {
                let schedule = cron::parse(&expr)?;
                cron::next_after(&schedule, fire_at, zone).map(millis)
            }
            None => None,
        };
        let run_id = format!("{automation_id}@{fire_ms}");

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO sched_runs \
                 (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
                 VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6)",
                params![run_id, automation_id, fire_ms, owner, lease_until, now_ms],
            )
            .map_err(db)?;
        if inserted == 1 {
            tx.execute(
                "UPDATE automations SET last_run_utc = ?1 WHERE id = ?2",
                params![fire_ms, automation_id],
            )
            .map_err(db)?;
        }
        tx.execute("UPDATE automations SET next_run_utc = ?1 WHERE id = ?2", params![next_ms, automation_id])
            .map_err(db)?;
        tx.commit().map_err(db)?;

        if inserted == 1 {
            fires.push(Fire { run_id, automation_id, fire_at });
        }
    }
    Ok(fires)
}

fn sweep_blocking(path: &Path, now: DateTime<Utc>) -> Result<usize, SchedError> {
    let conn = connect(path)?;
    let now_ms = millis(now);
    conn.execute(
        "UPDATE sched_runs SET state = 'interrupted', finished_at = ?1 WHERE state = 'running' AND lease_until <= ?1",
        [now_ms],
    )
    .map_err(db)
}
