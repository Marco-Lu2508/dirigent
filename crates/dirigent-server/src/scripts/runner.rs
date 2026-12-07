//! The script runner: starts runs as terminals of the terminal service, keeps the run metadata and answers output and
//! stop requests. Finishing a run lives in [`super::pump`]; the design is in [`super::terminal_bridge`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dirigent_protocol::api::{ErrorCode, ScriptOutputResponse};
use dirigent_store::Store;
use dirigent_types::{
    GlobalEvent, ProjectId, ProjectInfo, ProjectScript, ScriptRun, ScriptRunEvent, ScriptRunId,
    ScriptRunStatus, SessionId, TerminalId,
};

use super::output::OutputBuffer;
use super::pump::supervise;
use super::terminal_bridge::{escalate_stop, script_session, start_script_terminal};
use crate::error::HttpError;
use crate::hub::EventHub;
use crate::sessions::now_ms;
use crate::terminals::TerminalService;

/// Runs at once across all projects.
pub const MAX_RUNNING: usize = 8;
/// Ended runs kept per project for the bootstrap response and output replay.
pub const KEEP_ENDED: usize = 5;

/// One run as the runner holds it. Runs live in memory only.
pub(super) struct Run {
    /// The run as published to clients.
    pub info: ScriptRun,
    /// Decoded output of the run's terminal.
    pub output: OutputBuffer,
    /// Chat session of the run's terminal (the reserved script session of the project).
    pub session: SessionId,
    /// The terminal of the run; `None` when the terminal could not be created.
    pub terminal: Option<TerminalId>,
    /// Set by a stop request; decides between `Stopped` and the exit-based status.
    pub(super) stop_requested: bool,
}

/// State shared with the supervisor tasks of the runs.
pub(super) struct Shared {
    /// Durable state; receives exit codes.
    pub store: Arc<Store>,
    /// Event fan-out for `ScriptRun` events.
    pub hub: Arc<EventHub>,
    /// The terminal service that owns the terminals of the runs.
    pub terminals: Arc<TerminalService>,
    /// Every run the server still holds.
    pub runs: Mutex<HashMap<ScriptRunId, Run>>,
}

/// Locks the run table. A poisoned lock still holds consistent data, so it is taken anyway.
pub(super) fn lock(shared: &Shared) -> MutexGuard<'_, HashMap<ScriptRunId, Run>> {
    shared.runs.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Drops the oldest ended runs of `project` beyond [`KEEP_ENDED`]. Running runs are never dropped.
pub(super) fn prune_ended(runs: &mut HashMap<ScriptRunId, Run>, project: &ProjectId) {
    let mut ended: Vec<(i64, String)> = runs
        .values()
        .filter(|r| &r.info.project_id == project && r.info.status != ScriptRunStatus::Running)
        .map(|r| (r.info.started_at_ms, r.info.id.as_str().to_owned()))
        .collect();
    ended.sort();
    let excess = ended.len().saturating_sub(KEEP_ENDED);
    for (_, id) in ended.into_iter().take(excess) {
        runs.remove(&ScriptRunId::new(id));
    }
}

/// Runs project scripts as terminals and keeps their output in memory.
pub struct ScriptRunner {
    shared: Arc<Shared>,
}

impl ScriptRunner {
    /// A runner over the shared store, hub and terminal service. Nothing runs yet.
    #[must_use]
    pub fn new(store: Arc<Store>, hub: Arc<EventHub>, terminals: Arc<TerminalService>) -> Self {
        Self { shared: Arc::new(Shared { store, hub, terminals, runs: Mutex::new(HashMap::new()) }) }
    }

    /// Starts `script` of `project` as a terminal and returns the run as it started. `container` is the sandbox
    /// container of the project when its sandbox is on; `None` runs on the host.
    ///
    /// A script whose terminal cannot be created is recorded as a `Failed` run instead of an error.
    ///
    /// # Errors
    /// Returns `Conflict` if this script already runs or [`MAX_RUNNING`] runs are running.
    pub fn start(
        &self,
        project: &ProjectInfo,
        script: &ProjectScript,
        container: Option<&str>,
    ) -> Result<ScriptRun, HttpError> {
        let shared = &self.shared;
        let mut runs = lock(shared);
        if runs.values().any(|r| r.info.script_id == script.id && r.info.status == ScriptRunStatus::Running) {
            return Err(HttpError::new(ErrorCode::Conflict, "this script is already running"));
        }
        if runs.values().filter(|r| r.info.status == ScriptRunStatus::Running).count() >= MAX_RUNNING {
            return Err(HttpError::new(ErrorCode::Conflict, "too many script runs are running"));
        }
        let id = ScriptRunId::new(uuid::Uuid::now_v7().to_string());
        let mut info = ScriptRun {
            id: id.clone(),
            project_id: project.id.clone(),
            script_id: script.id.clone(),
            name: script.name.clone(),
            status: ScriptRunStatus::Running,
            started_at_ms: now_ms(),
            ended_at_ms: None,
            exit_code: None,
            output_len: 0,
            terminal_id: None,
        };
        let session = script_session(&project.id);

        // The terminal is made before `Started` is published, so the event already carries its id.
        let Ok(term) = start_script_terminal(&shared.terminals, project, script, container) else {
            shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Started(info.clone())));
            let mut failed = info;
            failed.status = ScriptRunStatus::Failed;
            failed.ended_at_ms = Some(now_ms());
            shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Ended(failed.clone())));
            let entry = Run {
                info: failed.clone(),
                output: OutputBuffer::default(),
                session,
                terminal: None,
                stop_requested: false,
            };
            runs.insert(id, entry);
            prune_ended(&mut runs, &project.id);
            return Ok(failed);
        };
        info.terminal_id = Some(term.id.clone());
        shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Started(info.clone())));
        let entry = Run {
            info: info.clone(),
            output: OutputBuffer::default(),
            session: session.clone(),
            terminal: Some(term.id.clone()),
            stop_requested: false,
        };
        runs.insert(id.clone(), entry);
        drop(runs);
        tokio::spawn(supervise(Arc::clone(shared), id, session, term.id, term.output));
        Ok(info)
    }

    /// Asks a run to stop: SIGTERM to its process group now, and the close of its terminal after the grace period.
    /// A run that already ended is left alone.
    ///
    /// # Errors
    /// Returns `NotFound` if no run with `run_id` is held.
    pub fn stop(&self, run_id: &ScriptRunId) -> Result<(), HttpError> {
        let mut runs = lock(&self.shared);
        let run = runs
            .get_mut(run_id)
            .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "script run not found"))?;
        request_stop(run, &self.shared.terminals);
        Ok(())
    }

    /// Asks every running run of `project` to stop.
    pub fn stop_project(&self, project: &ProjectId) {
        let mut runs = lock(&self.shared);
        for run in runs.values_mut().filter(|r| &r.info.project_id == project) {
            request_stop(run, &self.shared.terminals);
        }
    }

    /// Output of a run from byte offset `since` on. An offset older than the retained text starts at the oldest
    /// retained byte, and the response says where the text starts.
    ///
    /// # Errors
    /// Returns `NotFound` if no run with `run_id` is held.
    pub fn output(&self, run_id: &ScriptRunId, since: u64) -> Result<ScriptOutputResponse, HttpError> {
        let runs = lock(&self.shared);
        let run =
            runs.get(run_id).ok_or_else(|| HttpError::new(ErrorCode::NotFound, "script run not found"))?;
        let (offset, text) = run.output.read_from(since);
        Ok(ScriptOutputResponse { run: run.info.clone(), offset, text: text.to_owned() })
    }

    /// The chat session and terminal of a run, for the run view and for tests. `None` when the run has no terminal.
    ///
    /// # Errors
    /// Returns `NotFound` if no run with `run_id` is held.
    pub fn terminal(&self, run_id: &ScriptRunId) -> Result<Option<(SessionId, TerminalId)>, HttpError> {
        let runs = lock(&self.shared);
        let run =
            runs.get(run_id).ok_or_else(|| HttpError::new(ErrorCode::NotFound, "script run not found"))?;
        Ok(run.terminal.clone().map(|term| (run.session.clone(), term)))
    }

    /// Every run the server holds: running ones and the last ended ones of each project.
    #[must_use]
    pub fn runs(&self) -> Vec<ScriptRun> {
        lock(&self.shared).values().map(|r| r.info.clone()).collect()
    }
}

/// Marks a run as stopped by the user and starts its escalation. A second request changes nothing.
fn request_stop(run: &mut Run, terminals: &Arc<TerminalService>) {
    if run.info.status == ScriptRunStatus::Running
        && !run.stop_requested
        && let Some(term) = run.terminal.clone()
    {
        run.stop_requested = true;
        escalate_stop(terminals, run.session.clone(), term);
    }
}
