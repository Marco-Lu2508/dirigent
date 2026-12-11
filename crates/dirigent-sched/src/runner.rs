//! Scheduler runner: tick, fire and finish of automation runs through the agent drivers.
//!
//! [`Scheduler::tick`] sweeps runs whose lease ended, claims the due automations through [`AutomationStore::claim_due`]
//! and spawns one task per fire. A fire starts a new conversation through the driver (D5), sends the automation prompt
//! once and records the outcome on its run row. `tick` never sleeps; [`Scheduler::run_loop`] sleeps until the earliest
//! `next_run_utc`.
//!
//! Halt: when a halt checker is wired ([`Scheduler::with_halt_check`]), `tick` claims nothing while it is engaged
//! (the due slot stays due and fires once, coalesced, after the release), `run_now` is refused, a fire that starts
//! under an engaged halt is `skipped`, and a running fire polls the checker and cancels its session when the halt
//! engages. The server wires its global halt here.
//!
//! Fire bounds: a fire runs at most `lease` long. When the deadline passes (or the halt engages) the session gets
//! `Cancel` and then `Close` instead of running on; the lease sweep therefore only marks runs interrupted that this
//! process is not executing (see the store). The session id a driver reports is persisted on the run row as soon as
//! it is known, so the run history links to the transcript and [`dirigent_store`] active-run listing sees the fire.
//!
//! Agent binding: the automation's stored `agent_json` selects the driver. The first field among `agent`, `agentId`,
//! `agent_id`, `agent_session_id`, `id` whose value matches a configured driver's id wins; the historic stored
//! bindings (a bare `AgentBinding`, usually empty) that name no configured driver fall back to the first driver.

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use dirigent_drivers::{AgentDriver, SessionCommand, StartSession};
use dirigent_store::StoreError;
use dirigent_types::{RunState, SessionEventKind, SessionState, StopReason as TurnStop};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::SchedError;
use crate::delegation::HaltCheck;
use crate::source::{PickupReport, PickupTick};
use crate::store::{AutomationStore, Fire};

/// Identifier of a run row.
pub type RunId = String;

/// How long the loop waits when no automation has a next fire. A bounded wait, so an automation added while the
/// loop sleeps is picked up within this time.
const IDLE_WAKE: Duration = Duration::from_secs(60);

/// How long a statement waits for a lock held by another connection before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// How often a running fire re-checks the halt while it waits for the next session event.
const HALT_POLL: Duration = Duration::from_millis(100);

/// What one fire ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// `Succeeded`, `Failed`, `Interrupted` (cancel, timeout, halt) or `Skipped` (halted before the start).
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

    fn interrupted(session_id: Option<String>, error: impl Into<String>) -> Self {
        Self { state: RunState::Interrupted, session_id, error: Some(error.into()) }
    }

    fn skipped(error: impl Into<String>) -> Self {
        Self { state: RunState::Skipped, session_id: None, error: Some(error.into()) }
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
    halt: Option<Arc<dyn HaltCheck>>,
}

impl Scheduler {
    /// A scheduler over `store` that fires through `drivers`. `owner` names this process in the run leases, and
    /// `lease` is how long a run may run before it counts as interrupted; it is also the hard timeout of one fire.
    ///
    /// Which driver a fire uses is decided per automation from its stored agent binding (see the module docs);
    /// with no binding naming a driver the first one runs the fire.
    pub fn new(
        store: AutomationStore,
        drivers: Vec<Arc<dyn AgentDriver>>,
        owner: impl Into<String>,
        lease: Duration,
    ) -> Self {
        Self { store, drivers, owner: owner.into(), lease, pickup: None, halt: None }
    }

    /// Sets the task pickup that every tick runs after the automations (CO9). It asks only the projects that opted in.
    #[must_use]
    pub fn with_pickup(mut self, pickup: Arc<dyn PickupTick>) -> Self {
        self.pickup = Some(pickup);
        self
    }

    /// Wires the global halt: while it is engaged, ticks claim nothing, `run_now` is refused, and a fire in
    /// progress cancels its session. Without a checker the scheduler fires unhalted (its historic behaviour).
    #[must_use]
    pub fn with_halt_check(mut self, halt: Arc<dyn HaltCheck>) -> Self {
        self.halt = Some(halt);
        self
    }

    fn halted(&self) -> bool {
        self.halt.as_ref().is_some_and(|halt| halt.is_engaged())
    }

    /// Sweeps interrupted runs, claims every automation due at `now` and spawns one task per fire.
    ///
    /// While the global halt is engaged nothing is claimed: due slots stay due (and coalesce into one catch-up
    /// fire after the release). Store failures are recorded in [`TickReport::errors`] and do not stop the tick.
    /// Nothing here sleeps.
    pub async fn tick(&self, now: DateTime<Utc>) -> TickReport {
        let mut report = TickReport::default();
        match self.store.sweep_interrupted(now).await {
            Ok(swept) => report.swept = swept,
            Err(err) => report.errors.push(err.to_string()),
        }
        if !self.halted() {
            match self.store.claim_due(now, &self.owner, self.lease).await {
                Ok(fires) => report.runs = fires.into_iter().map(|fire| self.spawn_fire(fire, now)).collect(),
                Err(err) => report.errors.push(err.to_string()),
            }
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
    /// [`SchedError::NotFound`] if no automation has the id; [`SchedError::Conflict`] while the global halt is
    /// engaged or another fire of the same automation is still running; store errors otherwise.
    pub async fn run_now(&self, id: &str) -> Result<RunId, SchedError> {
        if self.halted() {
            return Err(SchedError::Conflict("orchestration is halted".to_owned()));
        }
        let now = Utc::now();
        let path = self.store.path().to_path_buf();
        let (owner, lease) = (self.owner.clone(), self.lease);
        let automation = id.to_owned();
        let blocking_path = path.clone();
        let run_id = blocking(move || {
            load_job_blocking(&blocking_path, &automation)?;
            insert_manual_blocking(&blocking_path, &automation, &owner, now, lease)
        })
        .await?;
        let execution = self.execute(id.to_owned(), run_id.clone(), now);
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
        let execution = self.execute(fire.automation_id, run_id.clone(), now);
        RunTask { run_id, handle: tokio::spawn(execution) }
    }

    fn execute(
        &self,
        automation_id: String,
        run_id: RunId,
        now: DateTime<Utc>,
    ) -> impl Future<Output = Result<RunOutcome, SchedError>> + Send + 'static {
        let store = self.store.clone();
        let drivers = self.drivers.clone();
        let halt = self.halt.clone();
        let lease = self.lease;
        async move { execute(store, drivers, halt, lease, automation_id, run_id, now).await }
    }

    async fn next_wake(&self) -> Result<Option<DateTime<Utc>>, SchedError> {
        let path = self.store.path().to_path_buf();
        blocking(move || next_wake_blocking(&path)).await
    }
}

/// Runs one fire to its end and writes the outcome to its run row.
async fn execute(
    store: AutomationStore,
    drivers: Vec<Arc<dyn AgentDriver>>,
    halt: Option<Arc<dyn HaltCheck>>,
    lease: Duration,
    automation_id: String,
    run_id: RunId,
    now: DateTime<Utc>,
) -> Result<RunOutcome, SchedError> {
    // Registered as executing in this process for the whole fire: the lease sweep must not declare this run
    // interrupted while its session is still alive. The guard unregisters on every exit, abort included.
    let _active = ActiveGuard::new(&store, &run_id);
    let path = store.path().to_path_buf();
    let load_path = path.clone();
    let load_id = automation_id.clone();
    let loaded = blocking(move || load_job_blocking(&load_path, &load_id)).await;
    let outcome = match loaded {
        Ok((prompt, cwd, agent_json)) => {
            if halt.as_ref().is_some_and(|check| check.is_engaged()) {
                RunOutcome::skipped("orchestration is halted")
            } else {
                let driver = select_driver(&drivers, &agent_json);
                drive(driver, &prompt, &cwd, lease, halt.as_deref(), &path, &run_id).await
            }
        }
        Err(err) => RunOutcome::failed(None, err.to_string()),
    };
    let state = outcome.state;
    let error = outcome.error.clone();
    let session_id = outcome.session_id.clone();
    blocking(move || finish_blocking(&path, &run_id, state, error.as_deref(), session_id.as_deref(), now))
        .await?;
    Ok(outcome)
}

/// Marks one run as executing in this process; unmarks it on drop (normal end, error or aborted task alike).
struct ActiveGuard {
    store: AutomationStore,
    run_id: String,
}

impl ActiveGuard {
    fn new(store: &AutomationStore, run_id: &str) -> Self {
        store.mark_active(run_id);
        Self { store: store.clone(), run_id: run_id.to_owned() }
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.store.unmark_active(&self.run_id);
    }
}

/// The driver a fire runs on: the one named by the automation's stored agent binding, else the first driver.
fn select_driver(drivers: &[Arc<dyn AgentDriver>], agent_json: &str) -> Option<Arc<dyn AgentDriver>> {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(agent_json) {
        for key in ["agent", "agentId", "agent_id", "agent_session_id", "id"] {
            if let Some(named) = value.get(key).and_then(serde_json::Value::as_str)
                && let Some(driver) = drivers.iter().find(|driver| driver.info().id.as_str() == named)
            {
                return Some(Arc::clone(driver));
            }
        }
    }
    drivers.first().cloned()
}

/// Starts a conversation, sends the prompt once and waits for the turn to end. The session is closed afterwards.
///
/// The wait is bounded by `timeout` (the run lease): at the deadline the session is cancelled and closed and the
/// outcome is `Interrupted`, never a success. The halt checker is polled while waiting; an engaged halt cancels
/// the session the same way. Only a turn ending with `EndTurn` counts as succeeded; `MaxTokens`,
/// `MaxTurnRequests`, `Refusal` and other stop reasons are `Failed`, a cancelled turn is `Interrupted`.
async fn drive(
    driver: Option<Arc<dyn AgentDriver>>,
    prompt: &str,
    cwd: &str,
    timeout: Duration,
    halt: Option<&dyn HaltCheck>,
    path: &Path,
    run_id: &str,
) -> RunOutcome {
    let Some(driver) = driver else {
        return RunOutcome::failed(None, "no agent driver is configured");
    };
    let mut session = match driver.start_session(StartSession::new(cwd)).await {
        Ok(session) => session,
        Err(err) => return RunOutcome::failed(None, err.to_string()),
    };
    let mut session_id = session.agent_session_id.clone();
    if let Some(id) = &session_id {
        persist_session(path, run_id, id).await;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    let (accepted_tx, accepted_rx) = oneshot::channel();
    let command = SessionCommand::Prompt { text: prompt.to_owned(), accepted: accepted_tx };
    if session.commands.send(command).await.is_err() {
        return RunOutcome::failed(session_id, "session closed before the prompt");
    }
    match tokio::time::timeout(deadline.saturating_duration_since(tokio::time::Instant::now()), accepted_rx)
        .await
    {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(err))) => return RunOutcome::failed(session_id, err.to_string()),
        Ok(Err(_)) => return RunOutcome::failed(session_id, "session closed before the prompt"),
        Err(_) => {
            let (reply, _answer) = oneshot::channel();
            let _ = session.commands.send(SessionCommand::Cancel { reply }).await;
            let _ = session.commands.send(SessionCommand::Close).await;
            return RunOutcome::interrupted(session_id, "timeout before the prompt was accepted");
        }
    }

    let outcome = loop {
        let slice = HALT_POLL.min(deadline.saturating_duration_since(tokio::time::Instant::now()));
        match tokio::time::timeout(slice, session.events.recv()).await {
            Ok(Some(SessionEventKind::AgentBound(binding))) => {
                session_id = Some(binding.agent_session_id.clone());
                persist_session(path, run_id, &binding.agent_session_id).await;
            }
            Ok(Some(SessionEventKind::TurnEnded { stop_reason })) => {
                break match stop_reason {
                    TurnStop::EndTurn => RunOutcome::succeeded(session_id),
                    TurnStop::Cancelled => RunOutcome::interrupted(session_id, "turn cancelled"),
                    other => RunOutcome::failed(session_id, format!("turn ended: {other:?}")),
                };
            }
            Ok(Some(SessionEventKind::StateChanged(SessionState::Failed { reason }))) => {
                break RunOutcome::failed(session_id, reason);
            }
            Ok(Some(SessionEventKind::Closed)) => {
                break RunOutcome::failed(session_id, "session closed before the turn finished");
            }
            Ok(Some(_)) => {}
            Ok(None) => break RunOutcome::failed(session_id, "session ended before the turn finished"),
            Err(_) => {
                if halt.is_some_and(HaltCheck::is_engaged) {
                    let (reply, _answer) = oneshot::channel();
                    let _ = session.commands.send(SessionCommand::Cancel { reply }).await;
                    let _ = session.commands.send(SessionCommand::Close).await;
                    break RunOutcome::interrupted(session_id, "halted");
                }
                if tokio::time::Instant::now() >= deadline {
                    let (reply, _answer) = oneshot::channel();
                    let _ = session.commands.send(SessionCommand::Cancel { reply }).await;
                    let _ = session.commands.send(SessionCommand::Close).await;
                    break RunOutcome::interrupted(
                        session_id,
                        "timeout: turn did not finish within the lease",
                    );
                }
            }
        }
    };
    let _ = session.commands.send(SessionCommand::Close).await;
    outcome
}

/// Records the session a fire runs in on its run row, so history and the active-run listing can see it.
async fn persist_session(path: &Path, run_id: &str, session_id: &str) {
    let owned_path = path.to_path_buf();
    let owned_run = run_id.to_owned();
    let owned_session = session_id.to_owned();
    let _ = blocking(move || {
        let conn = connect(&owned_path)?;
        conn.execute(
            "UPDATE sched_runs SET session_id = ?1 WHERE id = ?2 AND state = 'running'",
            params![owned_session, owned_run],
        )
        .map_err(db)?;
        Ok(())
    })
    .await;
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

/// Prompt, working directory and stored agent binding of an automation, read at fire time so an edit applies to
/// the next run.
fn load_job_blocking(path: &Path, id: &str) -> Result<(String, String, String), SchedError> {
    let conn = connect(path)?;
    conn.query_row("SELECT prompt, cwd, agent_json FROM automations WHERE id = ?1", [id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .optional()
    .map_err(db)?
    .ok_or_else(|| SchedError::NotFound(format!("automation {id}")))
}

/// Inserts a `running` run for an on-demand fire, leased to `owner`. Its fire instant is `now`.
///
/// Refused with [`SchedError::Conflict`] while another fire of the same automation is running (one at a time,
/// scheduled or manual). The check and the insert are one immediate transaction, so a race cannot slip between.
fn insert_manual_blocking(
    path: &Path,
    automation_id: &str,
    owner: &str,
    now: DateTime<Utc>,
    lease: Duration,
) -> Result<RunId, SchedError> {
    let mut conn = connect(path)?;
    let now_ms = now.timestamp_millis();
    let lease_ms = i64::try_from(lease.as_millis()).unwrap_or(i64::MAX);
    let lease_until = now_ms.saturating_add(lease_ms);
    let run_id = format!("{automation_id}@manual-{now_ms}-{}", uuid::Uuid::new_v4().simple());
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
    let running: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM sched_runs WHERE automation_id = ?1 AND state = 'running' LIMIT 1",
            [automation_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(db)?;
    if running.is_some() {
        return Err(SchedError::Conflict(format!("automation {automation_id} already has a running fire")));
    }
    tx.execute(
        "INSERT INTO sched_runs (id, automation_id, fire_at_utc, state, lease_owner, lease_until, started_at) \
         VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6)",
        params![run_id, automation_id, now_ms, owner, lease_until, now_ms],
    )
    .map_err(db)?;
    tx.execute("UPDATE automations SET last_run_utc = ?1 WHERE id = ?2", params![now_ms, automation_id])
        .map_err(db)?;
    tx.commit().map_err(db)?;
    Ok(run_id)
}

/// Writes the outcome of a run that is still `running`. A run the sweep already marked is left as it is.
fn finish_blocking(
    path: &Path,
    run_id: &str,
    state: RunState,
    error: Option<&str>,
    session_id: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(), SchedError> {
    let conn = connect(path)?;
    conn.execute(
        "UPDATE sched_runs SET state = ?1, finished_at = ?2, error = ?3, \
         session_id = COALESCE(?4, session_id) WHERE id = ?5 AND state = 'running'",
        params![state_name(state), now.timestamp_millis(), error, session_id, run_id],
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
