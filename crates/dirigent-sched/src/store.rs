//! Automation store: lease claims and the interrupted sweep, on the `dirigent-store` database file.
//!
//! Each call opens its own SQLite connection on the blocking pool, so two claimers race through SQLite's locks, not
//! through a shared mutex. The unique key `(automation_id, fire_at_utc)` on `sched_runs` is the claim (D4): a fire
//! whose insert is ignored by that key returns no fire.
//!
//! Fire policies enforced here:
//! - Overlap: at most one `running` run per automation. A due automation whose previous fire still runs is not
//!   claimed again (its `next_run_utc` stays put) until that run ends.
//! - Catch-up: after downtime or an overlap, at most one fire is replayed. The claim advances `next_run_utc` to the
//!   first occurrence after `now`, coalescing every missed intermediate slot into the single replayed fire.
//! - Honest sweep: a `running` run of this process (registered in `active`) is never marked `interrupted` by the
//!   lease sweep; only runs this process is not executing can be swept. Opening a store marks every `running` run
//!   `interrupted`, because no fire of a previous process is still executing in this one.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use dirigent_store::StoreError;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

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
///
/// Clones share the set of runs this process executes (`active`); the runner registers a fire there for its whole
/// lifetime so the sweep never declares a run interrupted while its session is still alive here.
#[derive(Debug, Clone)]
pub struct AutomationStore {
    path: PathBuf,
    active: Arc<Mutex<HashSet<String>>>,
}

impl AutomationStore {
    /// Opens the database at `path`, applying pending migrations through [`dirigent_store::Store::open`].
    ///
    /// Opening reconciles the runs of a previous process: every `running` run row is marked `interrupted`,
    /// because this process executes none of them yet.
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be opened or migrated.
    pub fn open(path: &Path) -> Result<Self, SchedError> {
        dirigent_store::Store::open(path)?;
        let store = Self { path: path.to_path_buf(), active: Arc::new(Mutex::new(HashSet::new())) };
        sweep_blocking(&store.path, Utc::now(), &store.active_snapshot(), true)?;
        Ok(store)
    }

    /// Claims every enabled automation whose `next_run_utc` is at or before `now` and that has no fire running.
    ///
    /// For each one, in a single transaction guarded on the automation still being enabled with the same
    /// `next_run_utc`: inserts a `running` run row leased to `owner` until `now + lease`, advances
    /// `next_run_utc` to the first occurrence after `now` (coalescing missed slots into this one replayed fire,
    /// or clears it for a one-shot), and returns the fire. An automation with a fire still running, or whose row
    /// changed between the due listing and the transaction (pause, edit), is skipped. A stored zone or cron that
    /// does not parse skips only its own automation (logged), never the whole claim.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written or the blocking task fails.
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

    /// Marks `running` runs whose lease ended at or before `now` as `interrupted`, except runs this process is
    /// executing right now (its sessions are still alive; the runner ends them itself at the timeout).
    ///
    /// Returns the number of runs marked.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written or the blocking task fails.
    pub async fn sweep_interrupted(&self, now: DateTime<Utc>) -> Result<usize, SchedError> {
        let path = self.path.clone();
        let active = self.active_snapshot();
        blocking(move || sweep_blocking(&path, now, &active, false)).await
    }

    /// Registers `run_id` as executing in this process. [`AutomationStore::unmark_active`] removes it again.
    pub(crate) fn mark_active(&self, run_id: &str) {
        self.active.lock().unwrap_or_else(PoisonError::into_inner).insert(run_id.to_owned());
    }

    /// Removes a run registered with [`AutomationStore::mark_active`].
    pub(crate) fn unmark_active(&self, run_id: &str) {
        self.active.lock().unwrap_or_else(PoisonError::into_inner).remove(run_id);
    }

    /// Snapshot of the runs this process executes right now.
    fn active_snapshot(&self) -> HashSet<String> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner).clone()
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
        let Some(fire_at) = DateTime::from_timestamp_millis(fire_ms) else {
            tracing::warn!(automation = %automation_id, "stored next_run_utc is invalid; skipping its claim");
            continue;
        };
        let Ok(zone) = zone_name.parse::<Tz>() else {
            tracing::warn!(automation = %automation_id, zone = %zone_name, "stored zone is invalid; skipping its claim");
            continue;
        };
        // Coalescing catch-up: the next fire is the first occurrence after `now`, so slots missed during
        // downtime (or while a previous fire ran) collapse into this single fire instead of a replay storm.
        let anchor = fire_at.max(now);
        let next_ms = match cron_expr {
            Some(expr) => match cron::parse(&expr) {
                Ok(schedule) => cron::next_after(&schedule, anchor, zone).map(millis),
                Err(error) => {
                    tracing::warn!(automation = %automation_id, %error, "stored cron is invalid; skipping its claim");
                    continue;
                }
            },
            None => None,
        };
        let run_id = format!("{automation_id}@{fire_ms}");

        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
        // Overlap guard: one running fire per automation. The next slot stays due and is claimed (once,
        // coalesced) after the running fire ends.
        let running: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM sched_runs WHERE automation_id = ?1 AND state = 'running' LIMIT 1",
                [&automation_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(db)?;
        if running.is_some() {
            continue;
        }
        let inserted = tx
            .execute(
                "INSERT OR IGNORE INTO sched_runs \
                 (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
                 VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6)",
                params![run_id, automation_id, fire_ms, owner, lease_until, now_ms],
            )
            .map_err(db)?;
        if inserted == 0 {
            continue;
        }
        // Guarded advance: only the automation row this claim read (still enabled, same next fire) moves.
        // A pause or edit between the due listing and this transaction loses the race and the claim is dropped.
        let advanced = tx
            .execute(
                "UPDATE automations SET last_run_utc = ?1, next_run_utc = ?2 \
                 WHERE id = ?3 AND enabled = 1 AND next_run_utc = ?4",
                params![fire_ms, next_ms, automation_id, fire_ms],
            )
            .map_err(db)?;
        if advanced == 0 {
            continue;
        }
        tx.commit().map_err(db)?;
        fires.push(Fire { run_id, automation_id, fire_at });
    }
    Ok(fires)
}

fn sweep_blocking(
    path: &Path,
    now: DateTime<Utc>,
    active: &HashSet<String>,
    all: bool,
) -> Result<usize, SchedError> {
    let conn = connect(path)?;
    let now_ms = millis(now);
    let expired: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT id FROM sched_runs WHERE state = 'running' AND (?1 = 1 OR lease_until <= ?2)")
            .map_err(db)?;
        let rows =
            stmt.query_map(params![i64::from(all), now_ms], |row| row.get::<_, String>(0)).map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)?
    };
    let mut marked = 0;
    for run_id in expired {
        // A run this process executes is not interrupted by the sweep: its session is still alive and the
        // runner writes the honest end itself (timeout, halt or turn end).
        if active.contains(&run_id) {
            continue;
        }
        let changed = conn
            .execute(
                "UPDATE sched_runs SET state = 'interrupted', finished_at = ?1 \
                 WHERE id = ?2 AND state = 'running'",
                params![now_ms, run_id],
            )
            .map_err(db)?;
        marked += changed;
    }
    Ok(marked)
}
