//! Run history: keyset-paginated run lists and the start-up sweep of interrupted runs.
//!
//! Runs are read from the `sched_runs` table on the store's database file. Pages are keyset-paginated by
//! `fire_at_utc` descending: the cursor is the fire instant of the last run returned, so a run inserted at the top
//! between two page requests neither repeats nor skips a row.

use chrono::{DateTime, Utc};
use dirigent_types::RunState;
use rusqlite::{Connection, params};

use crate::SchedError;
use crate::store::AutomationStore;

/// A stored value that does not parse back into its type.
fn corrupt_store(what: &str) -> SchedError {
    SchedError::Store(dirigent_store::StoreError::Rejected(format!("stored {what} is invalid")))
}

/// Smallest accepted page size.
pub const LIMIT_MIN: usize = 1;

/// Largest accepted page size.
pub const LIMIT_MAX: usize = 100;

/// Page size used when the caller has no preference.
pub const LIMIT_DEFAULT: usize = 20;

/// One fire of an automation, as recorded in the run history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Identifier of the run row.
    pub id: String,
    /// The automation the run belongs to.
    pub automation_id: String,
    /// The scheduled instant the run belongs to.
    pub fire_at: DateTime<Utc>,
    /// Current state of the run.
    pub state: RunState,
    /// When the run started.
    pub started_at: DateTime<Utc>,
    /// When the run finished; `None` while it is running.
    pub finished_at: Option<DateTime<Utc>>,
    /// The error text of a failed run.
    pub error: Option<String>,
    /// The agent session the fire ran in, once the driver reported one. Persisted on the run row so the
    /// history can link into the transcript; the wire type of the server route has no field for it yet.
    pub session_id: Option<String>,
}

/// One page of a keyset-paginated list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    /// The items of this page, in the list's order.
    pub items: Vec<T>,
    /// Pass this to the next call to get the page after this one; `None` when the list is exhausted.
    pub next_cursor: Option<i64>,
}

/// Lists the runs of one automation, newest fire first.
///
/// `cursor` is the `next_cursor` of the previous page (`None` for the first page). `limit` must be between
/// [`LIMIT_MIN`] and [`LIMIT_MAX`].
///
/// # Errors
///
/// [`SchedError::InvalidAutomation`] when `limit` is out of range; [`SchedError::Store`] when the database cannot be
/// read or a stored state is unknown.
pub fn list_runs(
    store: &AutomationStore,
    automation_id: &str,
    cursor: Option<i64>,
    limit: usize,
) -> Result<Page<Run>, SchedError> {
    if !(LIMIT_MIN..=LIMIT_MAX).contains(&limit) {
        return Err(SchedError::InvalidAutomation(format!(
            "limit must be {LIMIT_MIN} to {LIMIT_MAX}, got {limit}"
        )));
    }
    let conn = Connection::open(store.path()).map_err(db)?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(db)?;
    // One extra row tells whether another page exists without a second query.
    let fetch = i64::try_from(limit + 1).map_err(|_| corrupt_store("page limit"))?;
    let mut stmt = conn
        .prepare(
            "SELECT id, automation_id, fire_at_utc, state, started_at, finished_at, error, session_id FROM sched_runs \
             WHERE automation_id = ?1 AND (?2 IS NULL OR fire_at_utc < ?2) \
             ORDER BY fire_at_utc DESC LIMIT ?3",
        )
        .map_err(db)?;
    let raw = stmt
        .query_map(params![automation_id, cursor, fetch], |row| {
            Ok(RawRun {
                id: row.get(0)?,
                automation_id: row.get(1)?,
                fire_ms: row.get(2)?,
                state: row.get(3)?,
                started_ms: row.get(4)?,
                finished_ms: row.get(5)?,
                error: row.get(6)?,
                session_id: row.get(7)?,
            })
        })
        .map_err(db)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db)?;

    let has_more = raw.len() > limit;
    let mut items = Vec::with_capacity(raw.len().min(limit));
    for entry in raw.into_iter().take(limit) {
        items.push(entry.into_run()?);
    }
    let next_cursor = if has_more { items.last().map(|run| run.fire_at.timestamp_millis()) } else { None };
    Ok(Page { items, next_cursor })
}

/// A `sched_runs` row before its columns are converted to typed values.
struct RawRun {
    id: String,
    automation_id: String,
    fire_ms: i64,
    state: String,
    started_ms: i64,
    finished_ms: Option<i64>,
    error: Option<String>,
    session_id: Option<String>,
}

impl RawRun {
    fn into_run(self) -> Result<Run, SchedError> {
        Ok(Run {
            id: self.id,
            automation_id: self.automation_id,
            fire_at: instant(self.fire_ms)?,
            state: parse_state(&self.state)?,
            started_at: instant(self.started_ms)?,
            finished_at: self.finished_ms.map(instant).transpose()?,
            error: self.error,
            session_id: self.session_id,
        })
    }
}

fn instant(ms: i64) -> Result<DateTime<Utc>, SchedError> {
    DateTime::from_timestamp_millis(ms).ok_or_else(|| corrupt_store("run time"))
}

fn parse_state(text: &str) -> Result<RunState, SchedError> {
    match text {
        "running" => Ok(RunState::Running),
        "succeeded" => Ok(RunState::Succeeded),
        "failed" => Ok(RunState::Failed),
        "interrupted" => Ok(RunState::Interrupted),
        "skipped" => Ok(RunState::Skipped),
        _ => Err(corrupt_store("run state")),
    }
}

fn db(err: rusqlite::Error) -> SchedError {
    SchedError::Store(dirigent_store::StoreError::Sqlite(err))
}
