//! Scheduler runner: tick, fire and finish of automation runs through the agent drivers.
//!
//! [`Scheduler::tick`] sweeps runs whose lease ended, claims the due automations through [`AutomationStore::claim_due`]
//! and spawns one task per fire. A fire starts a new conversation through the driver (D5), sends the automation prompt
//! once and records the outcome on its run row. `tick` never sleeps; [`Scheduler::run_loop`] sleeps until the earliest
//! `next_run_utc`.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use dirigent_drivers::{AgentDriver, SessionCommand, StartSession};
use dirigent_store::StoreError;
use dirigent_types::{RunState, SessionEventKind, SessionState};
use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::SchedError;
use crate::source::{PickupReport, PickupTick};
use crate::store::{AutomationStore, Fire};

/// Identifier of a run row.
pub type RunId = String;

/// How long the loop waits when no automation has a next fire. A bounded wait, so an automation added while the
/// loop sleeps is picked up within this time.
const IDLE_WAKE: Duration = Duration::from_secs(60);

/// How long a statement waits for a lock held by another connection before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// What one fire ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// `Succeeded` or `Failed`.
    pub state: RunState,
    /// The agent's session id for the conversation the run created, when the agent reported one.
    pub session_id: Option<String>,
    /// The error text of a failed run.
    pub error: Option<String>,
}

impl RunOutcome {
    fn succeeded(session_id: Option<String>) -> Self {
        Self { state: RunState::Succeeded, session_id, error: None }
    }

    fn failed(session_id: Option<String>, error: impl Into<String>) -> Self {
        Self { state: RunState::Failed, session_id, error: Some(error.into()) }
    }
}

/// A fire running in its own task.
#[derive(Debug)]
pub struct RunTask {
    /// The run row the task finishes.
    pub run_id: RunId,
    /// Resolves to the outcome once the run row is written.
    pub handle: JoinHandle<Result<RunOutcome, SchedError>>,
}

/// What one [`Scheduler::tick`] did.
#[derive(Debug, Default)]
pub struct TickReport {
    /// Runs marked `interrupted` by the sweep.
    pub swept: usize,
    /// One task per fire claimed by this tick.
    pub runs: Vec<RunTask>,
    /// Store failures of the sweep or the claim, as text. The tick carries on after them.
    pub errors: Vec<String>,
    /// What the task pickup did in this tick; `None` when no pickup is set (CO9).
    pub pickup: Option<PickupReport>,
}

/// Fires automations: claims due ones on each tick and runs them through the drivers.
pub struct Scheduler {
    store: AutomationStore,
    drivers: Vec<Arc<dyn AgentDriver>>,
    owner: String,
    lease: Duration,
    pickup: Option<Arc<dyn PickupTick>>,
}

impl Scheduler {
    /// A scheduler over `store` that fires through `drivers`. `owner` names this process in the run leases, and
    /// `lease` is how long a run may run before it counts as interrupted.
    ///
    /// The automation's agent binding carries no agent id, so every fire uses the first driver in `drivers`.
    pub fn new(
        store: AutomationStore,
        drivers: Vec<Arc<dyn AgentDriver>>,
        owner: impl Into<String>,
        lease: Duration,
    ) -> Self {
        Self { store, drivers, owner: owner.into(), lease, pickup: None }
    }

    /// Sets the task pickup that every tick runs after the automations (CO9). It asks only the projects that opted in.
    #[must_use]
    pub fn with_pickup(mut self, pickup: Arc<dyn PickupTick>) -> Self {
        self.pickup = Some(pickup);
        self
    }

    /// Sweeps interrupted runs, claims every automation due at `now` and spawns one task per fire.
    ///
    /// Store failures are recorded in [`TickReport::errors`] and do not stop the tick. Nothing here sleeps.
    pub async fn tick(&self, now: DateTime<Utc>) -> TickReport {
        let mut report = TickReport::default();
        match self.store.sweep_interrupted(now).await {
            Ok(swept) => report.swept = swept,
            Err(err) => report.errors.push(err.to_string()),
        }
        match self.store.claim_due(now, &self.owner, self.lease).await {
            Ok(fires) => report.runs = fires.into_iter().map(|fire| self.spawn_fire(fire, now)).collect(),
            Err(err) => report.errors.push(err.to_string()),
        }
        if let Some(pickup) = &self.pickup {
            report.pickup = Some(pickup.tick().await);
        }
        report
    }

    /// Runs an automation once now, whether or not it is enabled. Its `next_run_utc` does not change.
    ///
    /// The run continues in a detached task. Its outcome is written to the run row.
    ///
    /// # Errors
    ///
    /// [`SchedError::NotFound`] if no automation has the id; store errors otherwise.
    pub async fn run_now(&self, id: &str) -> Result<RunId, SchedError> {
        let now = Utc::now();
        let path = self.store.path().to_path_buf();
        let (owner, lease, automation) = (self.owner.clone(), self.lease, id.to_owned());
        let blocking_path = path.clone();
        let run_id = blocking(move || {
            load_job_blocking(&blocking_path, &automation)?;
            insert_manual_blocking(&blocking_path, &automation, &owner, now, lease)
        })
        .await?;
        let execution = execute(path, self.driver(), id.to_owned(), run_id.clone(), now);
        tokio::spawn(execution);
        Ok(run_id)
    }

    /// Runs the scheduler until `shutdown` resolves: tick, then sleep until the earliest `next_run_utc` (or
    /// [`IDLE_WAKE`] when none), then tick again.
    pub async fn run_loop<S>(self, shutdown: S)
    where
        S: Future<Output = ()> + Send,
    {
        tokio::pin!(shutdown);
        loop {
            // Tasks of this tick keep running after the report is dropped; a failed tick is retried on the next one.
            let _report = self.tick(Utc::now()).await;
            let delay = match self.next_wake().await {
                Ok(Some(at)) => (at - Utc::now()).to_std().unwrap_or(Duration::ZERO),
                _ => IDLE_WAKE,
            };
            let deadline = tokio::time::Instant::now() + delay;
            tokio::select! {
                () = tokio::time::sleep_until(deadline) => {}
                () = &mut shutdown => return,
            }
        }
    }

    fn spawn_fire(&self, fire: Fire, now: DateTime<Utc>) -> RunTask {
        let run_id = fire.run_id.clone();
        let execution =
            execute(self.store.path().to_path_buf(), self.driver(), fire.automation_id, run_id.clone(), now);
        RunTask { run_id, handle: tokio::spawn(execution) }
    }

    fn driver(&self) -> Option<Arc<dyn AgentDriver>> {
        self.drivers.first().cloned()
    }

    async fn next_wake(&self) -> Result<Option<DateTime<Utc>>, SchedError> {
        let path = self.store.path().to_path_buf();
        blocking(move || next_wake_blocking(&path)).await
    }
}

/// Runs one fire to its end and writes the outcome to its run row.
async fn execute(
    path: PathBuf,
    driver: Option<Arc<dyn AgentDriver>>,
    automation_id: String,
    run_id: RunId,
    now: DateTime<Utc>,
) -> Result<RunOutcome, SchedError> {
    let load_path = path.clone();
    let loaded = blocking(move || load_job_blocking(&load_path, &automation_id)).await;
    let outcome = match loaded {
        Ok((prompt, cwd)) => drive(driver, &prompt, &cwd).await,
        Err(err) => RunOutcome::failed(None, err.to_string()),
    };
    let state = outcome.state;
    let error = outcome.error.clone();
    blocking(move || finish_blocking(&path, &run_id, state, error.as_deref(), now)).await?;
    Ok(outcome)
}

/// Starts a conversation, sends the prompt once and waits for the turn to end. The session is closed afterwards.
async fn drive(driver: Option<Arc<dyn AgentDriver>>, prompt: &str, cwd: &str) -> RunOutcome {
    let Some(driver) = driver else {
        return RunOutcome::failed(None, "no agent driver is configured");
    };
    let mut session = match driver.start_session(StartSession::new(cwd)).await {
        Ok(session) => session,
        Err(err) => return RunOutcome::failed(None, err.to_string()),
    };
    let mut session_id = session.agent_session_id.clone();
    let (accepted_tx, accepted_rx) = oneshot::channel();
    let command = SessionCommand::Prompt { text: prompt.to_owned(), accepted: accepted_tx };
    if session.commands.send(command).await.is_err() {
        return RunOutcome::failed(session_id, "session closed before the prompt");
    }
    match accepted_rx.await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => return RunOutcome::failed(session_id, err.to_string()),
        Err(_) => return RunOutcome::failed(session_id, "session closed before the prompt"),
    }

    let outcome = loop {
        match session.events.recv().await {
            Some(SessionEventKind::AgentBound(binding)) => session_id = Some(binding.agent_session_id),
            Some(SessionEventKind::TurnEnded { .. }) => break RunOutcome::succeeded(session_id),
            Some(SessionEventKind::StateChanged(SessionState::Failed { reason })) => {
                break RunOutcome::failed(session_id, reason);
            }
            Some(_) => {}
            None => break RunOutcome::failed(session_id, "session ended before the turn finished"),
        }
    };
    let _ = session.commands.send(SessionCommand::Close).await;
    outcome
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

fn connect(path: &Path) -> Result<Connection, SchedError> {
    let conn = Connection::open(path).map_err(db)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(db)?;
    conn.pragma_update(None, "foreign_keys", true).map_err(db)?;
    Ok(conn)
}

/// Prompt and working directory of an automation, read at fire time so an edit applies to the next run.
fn load_job_blocking(path: &Path, id: &str) -> Result<(String, String), SchedError> {
    let conn = connect(path)?;
    conn.query_row("SELECT prompt, cwd FROM automations WHERE id = ?1", [id], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })
    .optional()
    .map_err(db)?
    .ok_or_else(|| SchedError::NotFound(format!("automation {id}")))
}

/// Inserts a `running` run for an on-demand fire, leased to `owner`. Its fire instant is `now`.
fn insert_manual_blocking(
    path: &Path,
    automation_id: &str,
    owner: &str,
    now: DateTime<Utc>,
    lease: Duration,
) -> Result<RunId, SchedError> {
    let conn = connect(path)?;
    let now_ms = now.timestamp_millis();
    let lease_ms = i64::try_from(lease.as_millis()).unwrap_or(i64::MAX);
    let lease_until = now_ms.saturating_add(lease_ms);
    let run_id = format!("{automation_id}@manual-{now_ms}");
    conn.execute(
        "INSERT INTO sched_runs (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
         VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6)",
        params![run_id, automation_id, now_ms, owner, lease_until, now_ms],
    )
    .map_err(db)?;
    conn.execute("UPDATE automations SET last_run_utc = ?1 WHERE id = ?2", params![now_ms, automation_id])
        .map_err(db)?;
    Ok(run_id)
}

/// Writes the outcome of a run that is still `running`. A run the sweep already marked is left as it is.
fn finish_blocking(
    path: &Path,
    run_id: &str,
    state: RunState,
    error: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(), SchedError> {
    let conn = connect(path)?;
    conn.execute(
        "UPDATE sched_runs SET state = ?1, finished_at = ?2, error = ?3 WHERE id = ?4 AND state = 'running'",
        params![state_name(state), now.timestamp_millis(), error, run_id],
    )
    .map_err(db)?;
    Ok(())
}

fn state_name(state: RunState) -> &'static str {
    match state {
        RunState::Running => "running",
        RunState::Succeeded => "succeeded",
        RunState::Failed => "failed",
        RunState::Interrupted => "interrupted",
        RunState::Skipped => "skipped",
    }
}

/// The earliest `next_run_utc` of an enabled automation, or `None` when nothing is scheduled.
fn next_wake_blocking(path: &Path) -> Result<Option<DateTime<Utc>>, SchedError> {
    let conn = connect(path)?;
    let earliest: Option<i64> = conn
        .query_row(
            "SELECT MIN(next_run_utc) FROM automations WHERE enabled = 1 AND next_run_utc IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .map_err(db)?;
    earliest
        .map(|ms| {
            DateTime::from_timestamp_millis(ms).ok_or_else(|| {
                SchedError::Store(StoreError::Rejected("stored next_run_utc is invalid".to_owned()))
            })
        })
        .transpose()
}
