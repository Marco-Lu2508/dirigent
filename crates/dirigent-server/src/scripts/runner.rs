//! The script runner: starts runs, keeps their state in memory and answers output and stop requests. Finishing a run
//! lives in [`super::pump`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dirigent_protocol::api::{ErrorCode, ScriptOutputResponse};
use dirigent_store::Store;
use dirigent_types::{
    GlobalEvent, ProjectId, ProjectInfo, ProjectScript, ScriptRun, ScriptRunEvent, ScriptRunId,
    ScriptRunStatus,
};
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::sync::Notify;

use super::command::build_command;
use super::output::OutputBuffer;
use super::pump::supervise;
use crate::error::HttpError;
use crate::hub::EventHub;
use crate::sessions::now_ms;

/// Runs at once across all projects.
pub const MAX_RUNNING: usize = 8;
/// Ended runs kept per project for the bootstrap response and output replay.
pub const KEEP_ENDED: usize = 5;

/// One run as the runner holds it. Runs live in memory only.
pub(super) struct Run {
    /// The run as published to clients.
    pub info: ScriptRun,
    /// Retained decoded output.
    pub output: OutputBuffer,
    /// Process group id (the child's pid, since the child leads its own group).
    pub pgid: Option<i32>,
    /// Wakes the supervisor when a stop is requested.
    pub stop: Arc<Notify>,
    /// Set by a stop request; decides between `Stopped` and the exit-based status.
    pub stop_requested: bool,
}

/// State shared with the supervisor tasks of the runs.
pub(super) struct Shared {
    /// Durable state; receives exit codes.
    pub store: Arc<Store>,
    /// Event fan-out for `ScriptRun` events.
    pub hub: Arc<EventHub>,
    /// Every run the server still holds.
    pub runs: Mutex<HashMap<ScriptRunId, Run>>,
}

/// Locks the run table. A poisoned lock still holds consistent data, so it is taken anyway.
pub(super) fn lock(shared: &Shared) -> MutexGuard<'_, HashMap<ScriptRunId, Run>> {
    shared.runs.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends `sig` to a process group. A group that is already gone is not an error.
pub(super) fn signal_group(pgid: Option<i32>, sig: Signal) {
    if let Some(pid) = pgid.and_then(Pid::from_raw)
        && let Err(err) = kill_process_group(pid, sig)
    {
        tracing::debug!(error = %err, "signal to script process group not delivered");
    }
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

/// Runs project scripts and keeps their output in memory.
pub struct ScriptRunner {
    shared: Arc<Shared>,
}

impl ScriptRunner {
    /// A runner over the shared store and hub. Nothing runs yet.
    #[must_use]
    pub fn new(store: Arc<Store>, hub: Arc<EventHub>) -> Self {
        Self { shared: Arc::new(Shared { store, hub, runs: Mutex::new(HashMap::new()) }) }
    }

    /// Starts `script` in the folder of `project` and returns the run as it started.
    ///
    /// A script that cannot start is recorded as a `Failed` run instead of an error.
    ///
    /// # Errors
    ///
    /// Returns `Conflict` if this script already runs or [`MAX_RUNNING`] runs are running.
    pub fn start(&self, project: &ProjectInfo, script: &ProjectScript) -> Result<ScriptRun, HttpError> {
        let shared = &self.shared;
        let mut runs = lock(shared);
        if runs.values().any(|r| r.info.script_id == script.id && r.info.status == ScriptRunStatus::Running) {
            return Err(HttpError::new(ErrorCode::Conflict, "this script is already running"));
        }
        if runs.values().filter(|r| r.info.status == ScriptRunStatus::Running).count() >= MAX_RUNNING {
            return Err(HttpError::new(ErrorCode::Conflict, "too many script runs are running"));
        }
        let id = ScriptRunId::new(uuid::Uuid::now_v7().to_string());
        let info = ScriptRun {
            id: id.clone(),
            project_id: project.id.clone(),
            script_id: script.id.clone(),
            name: script.name.clone(),
            status: ScriptRunStatus::Running,
            started_at_ms: now_ms(),
            ended_at_ms: None,
            exit_code: None,
            output_len: 0,
        };
        shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Started(info.clone())));

        let mut cmd = build_command(&project.path, &project.name, &script.command, std::env::vars_os());
        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::warn!(error = %err, script = %script.id, "script could not start");
                let mut failed = info.clone();
                failed.status = ScriptRunStatus::Failed;
                failed.ended_at_ms = Some(now_ms());
                shared.hub.publish_global(GlobalEvent::ScriptRun(ScriptRunEvent::Ended(failed.clone())));
                runs.insert(id, run_entry(failed.clone(), None, Arc::new(Notify::new())));
                prune_ended(&mut runs, &project.id);
                return Ok(failed);
            }
        };
        let Some(stdout) = child.stdout.take() else {
            return Err(HttpError::internal());
        };
        let pgid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let stop = Arc::new(Notify::new());
        runs.insert(id.clone(), run_entry(info.clone(), pgid, Arc::clone(&stop)));
        drop(runs);
        tokio::spawn(supervise(child, stdout, Arc::clone(shared), id, stop, pgid));
        Ok(info)
    }

    /// Asks a run to stop: SIGTERM to its process group now, SIGKILL after three seconds. A run that already ended
    /// is left alone.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` if no run with `run_id` is held.
    pub fn stop(&self, run_id: &ScriptRunId) -> Result<(), HttpError> {
        let mut runs = lock(&self.shared);
        let run = runs
            .get_mut(run_id)
            .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "script run not found"))?;
        request_stop(run);
        Ok(())
    }

    /// Asks every running run of `project` to stop.
    pub fn stop_project(&self, project: &ProjectId) {
        let mut runs = lock(&self.shared);
        for run in runs.values_mut().filter(|r| &r.info.project_id == project) {
            request_stop(run);
        }
    }

    /// Output of a run from byte offset `since` on. An offset older than the retained text starts at the oldest
    /// retained byte, and the response says where the text starts.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` if no run with `run_id` is held.
    pub fn output(&self, run_id: &ScriptRunId, since: u64) -> Result<ScriptOutputResponse, HttpError> {
        let runs = lock(&self.shared);
        let run =
            runs.get(run_id).ok_or_else(|| HttpError::new(ErrorCode::NotFound, "script run not found"))?;
        let (offset, text) = run.output.read_from(since);
        Ok(ScriptOutputResponse { run: run.info.clone(), offset, text: text.to_owned() })
    }

    /// Every run the server holds: running ones and the last ended ones of each project.
    #[must_use]
    pub fn runs(&self) -> Vec<ScriptRun> {
        lock(&self.shared).values().map(|r| r.info.clone()).collect()
    }
}

impl Drop for ScriptRunner {
    fn drop(&mut self) {
        let runs = lock(&self.shared);
        for run in runs.values().filter(|r| r.info.status == ScriptRunStatus::Running) {
            signal_group(run.pgid, Signal::KILL);
        }
    }
}

/// Marks a run as stopped by the user and wakes its supervisor. A second request changes nothing.
fn request_stop(run: &mut Run) {
    if run.info.status == ScriptRunStatus::Running && !run.stop_requested {
        run.stop_requested = true;
        run.stop.notify_one();
    }
}

/// A fresh table entry for a run.
fn run_entry(info: ScriptRun, pgid: Option<i32>, stop: Arc<Notify>) -> Run {
    Run { info, output: OutputBuffer::default(), pgid, stop, stop_requested: false }
}
