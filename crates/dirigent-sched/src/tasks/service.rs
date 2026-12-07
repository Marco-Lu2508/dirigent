//! The task service (CO6): a task is created as a draft, run in its own worktree, followed to its end and cancelled.
//! `approve`, `reject` and `answer` are in `review` and `answer` (CO9). The prompt is stored in the task row, so `run`
//! works after a restart.
//!
//! Concurrency rules:
//! - A task state changes only through [`Inner::advance`], a compare-and-set on the stored state, so two callers that
//!   race for the same transition cannot both win (two `run` calls start one run).
//! - The std mutexes (diff cache, watcher handles) are never held across an `.await`.
//! - Every run has one watcher task (see `watch`); the service aborts the watchers when it is dropped.
//! - Time comes from the injected clock; nothing here sleeps.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use dirigent_drivers::ask::Clock;
use dirigent_store::Store;
use dirigent_store::orch::{AuditAction, MAX_PROMPT_BYTES, NewDraftTask};
use dirigent_types::diff::DiffFiles;
use dirigent_types::{Actor, AgentRef, OrchEvent, SandboxPolicy, TaskDraft, TaskId, TaskRunId, TaskState};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use super::git_port::GitPort;
use super::meter::TaskMeter;
use super::paths::{self, Removal};
use super::review::MergePort;
use super::state::{TaskEvent, transition};
use crate::delegation::HaltCheck;
use crate::error::OrchError;
use crate::spawn::{SessionSpawner, StopReason};

const EVENT_CAPACITY: usize = 256;

/// Whether a container engine is available for `sandbox = required` runs.
pub trait SandboxProbe: Send + Sync + 'static {
    /// `true` when a sandboxed run can start.
    fn engine_available(&self) -> bool;
}

/// A [`SandboxProbe`] with a fixed answer.
#[derive(Debug, Clone, Copy)]
pub struct StaticProbe(pub bool);

impl SandboxProbe for StaticProbe {
    fn engine_available(&self) -> bool {
        self.0
    }
}

/// Settings of the task service.
#[derive(Debug, Clone)]
pub struct TaskConfig {
    /// `DIRIGENT_HOME`: worktrees live in `<home>/tasks`. Must be absolute.
    pub home: PathBuf,
    /// The agent that runs tasks.
    pub agent: AgentRef,
}

/// What [`TaskService::cleanup`] removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cleanup {
    /// Runs whose worktree and branch were handled.
    pub runs: usize,
    /// `true` when the task directory was removed.
    pub dir_removed: bool,
}

/// What the run watchers share with the service.
pub(super) struct Inner<G: GitPort, S: SessionSpawner, C: Clock> {
    pub store: Arc<Store>,
    pub git: G,
    pub spawner: S,
    pub clock: C,
    pub halt: Arc<dyn HaltCheck>,
    pub meter: Arc<dyn TaskMeter>,
    pub sandbox: Arc<dyn SandboxProbe>,
    pub config: TaskConfig,
    pub events: broadcast::Sender<OrchEvent>,
    pub diffs: Mutex<HashMap<TaskId, DiffFiles>>,
    pub watchers: Mutex<HashMap<TaskRunId, JoinHandle<()>>>,
    /// The only way `approve` touches git; set once at wiring time (`with_merge_port`).
    pub merge: OnceLock<Arc<dyn MergePort>>,
    /// One merge or rejection at a time: the main worktree is shared and `approve` must not race `reject`.
    pub merge_lock: tokio::sync::Mutex<()>,
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn store_err(error: &dirigent_store::StoreError) -> OrchError {
    OrchError::Store(error.to_string())
}

pub(super) fn git_err(error: &dirigent_git::GitError) -> OrchError {
    OrchError::Git(error.to_string())
}

impl<G: GitPort, S: SessionSpawner, C: Clock> Inner<G, S, C> {
    pub(super) fn emit(&self, task: &TaskId, state: TaskState) {
        let _ = self.events.send(OrchEvent::TaskState { task: task.clone(), state });
    }

    /// Applies `event` to the stored state `from`. `Ok(None)` means the task was no longer in `from`.
    pub(super) fn advance(
        &self,
        task: &TaskId,
        from: TaskState,
        event: TaskEvent,
    ) -> Result<Option<TaskState>, OrchError> {
        let next = transition(from, event)?;
        if self.store.orch().swap_task_state(task, from, next).map_err(|e| store_err(&e))? {
            self.emit(task, next);
            Ok(Some(next))
        } else {
            Ok(None)
        }
    }

    /// Writes an audit entry; a failure is logged (the state change it describes has happened).
    pub(super) fn audit(&self, actor: Actor, action: AuditAction, subject: &str, payload: &Value) {
        if let Err(error) = self.store.orch_audit().record(actor, action, subject, payload) {
            tracing::warn!(%error, subject, "writing an audit entry failed");
        }
    }
}

/// Creates, runs and cancels tasks. Share it behind an `Arc`.
pub struct TaskService<G: GitPort, S: SessionSpawner, C: Clock> {
    pub(super) inner: Arc<Inner<G, S, C>>,
}

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// A service over `store`. `meter` counts the budget of runs, `sandbox` answers whether `required` runs can start.
    #[allow(clippy::too_many_arguments)] // the service is wired from independent seams
    pub fn new(
        store: Arc<Store>,
        git: G,
        spawner: S,
        clock: C,
        halt: Arc<dyn HaltCheck>,
        meter: Arc<dyn TaskMeter>,
        sandbox: Arc<dyn SandboxProbe>,
        config: TaskConfig,
    ) -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let inner = Inner {
            store,
            git,
            spawner,
            clock,
            halt,
            meter,
            sandbox,
            config,
            events,
            diffs: Mutex::new(HashMap::new()),
            watchers: Mutex::new(HashMap::new()),
            merge: OnceLock::new(),
            merge_lock: tokio::sync::Mutex::new(()),
        };
        Self { inner: Arc::new(inner) }
    }

    /// The task events of this service (`OrchEvent::TaskState`). A receiver that falls behind loses the oldest.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<OrchEvent> {
        self.inner.events.subscribe()
    }

    /// Creates a task in state `draft`.
    ///
    /// # Errors
    ///
    /// `OrchError::NotAllowed` for an invalid title, prompt or base branch, and for `sandbox = off` requested by
    /// anyone but a user; `OrchError::NotFound` for an unknown project; `OrchError::Store`.
    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)] // the published contract is async (P3-orch.md)
    pub async fn create(&self, draft: TaskDraft, by: Actor) -> Result<TaskId, OrchError> {
        let inner = &self.inner;
        if draft.sandbox == SandboxPolicy::Off && !matches!(by, Actor::User(_)) {
            return Err(OrchError::NotAllowed);
        }
        paths::check_title(&draft.title)?;
        dirigent_git::paths::check_ref_name(&draft.base_branch).map_err(|_| OrchError::NotAllowed)?;
        if draft.prompt.trim().is_empty() || draft.prompt.len() > MAX_PROMPT_BYTES {
            return Err(OrchError::NotAllowed);
        }
        let project = inner.store.get_project(&draft.project).map_err(|e| store_err(&e))?;
        if project.is_none() {
            return Err(OrchError::NotFound);
        }
        let new = NewDraftTask {
            project: draft.project,
            title: draft.title,
            prompt_hash: hash_hex(draft.prompt.as_bytes()),
            prompt: draft.prompt,
            base_branch: draft.base_branch,
            budget: draft.budget,
            ask: draft.ask,
            sandbox: draft.sandbox,
        };
        let id = inner
            .store
            .orch()
            .insert_draft_task(&new, &by, inner.clock.now_ms())
            .map_err(|e| store_err(&e))?;
        inner.emit(&id, TaskState::Draft);
        Ok(id)
    }

    /// Cancels a task and removes its worktree and branch. Only a user may cancel.
    ///
    /// # Errors
    ///
    /// `OrchError::Forbidden` unless `by` is a user; `OrchError::NotFound`; `OrchError::InvalidTransition` from a
    /// terminal state; `OrchError::Store`.
    pub async fn cancel(&self, id: &TaskId, by: Actor) -> Result<(), OrchError> {
        let inner = &self.inner;
        if !matches!(by, Actor::User(_)) {
            return Err(OrchError::Forbidden);
        }
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let run = inner.store.orch().latest_task_run(id).map_err(|e| store_err(&e))?;
        if inner.advance(id, row.state, TaskEvent::Cancel)?.is_none() {
            let from = format!("{:?}", row.state);
            return Err(OrchError::InvalidTransition { from, event: "cancel".to_owned() });
        }
        if let Some(run) = run.filter(|run| run.ended_at_ms.is_none()) {
            if let Some(handle) = lock(&inner.watchers).remove(&run.id) {
                handle.abort();
            }
            if let Some(session) = &run.session
                && let Err(error) = inner.spawner.stop(session.clone(), StopReason::User).await
            {
                tracing::warn!(task = id.as_str(), code = error.code(), "stopping the cancelled run failed");
            }
            let at = inner.clock.now_ms();
            inner.store.orch().end_task_run(&run.id, "cancelled", at).map_err(|e| store_err(&e))?;
        }
        inner.audit(
            by.clone(),
            AuditAction::Stopped,
            id.as_str(),
            &serde_json::json!({ "task": id.as_str() }),
        );
        self.cleanup(id, by).await.map(|_| ())
    }

    /// The files the latest run changed against its base commit. Computed once per task and kept in memory.
    ///
    /// # Errors
    ///
    /// `OrchError::NotFound` when the task never ran or its worktree is gone; `OrchError::Git`.
    pub async fn diff(&self, id: &TaskId) -> Result<DiffFiles, OrchError> {
        let inner = &self.inner;
        if let Some(files) = lock(&inner.diffs).get(id) {
            return Ok(files.clone());
        }
        let run =
            inner.store.orch().latest_task_run(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let root =
            std::fs::canonicalize(paths::task_root(&inner.config.home)).map_err(|_| OrchError::NotFound)?;
        let target = PathBuf::from(&run.worktree_path);
        let Ok(paths::Resolved::Tree(worktree)) = paths::resolve_removal(&root, &target) else {
            return Err(OrchError::NotFound);
        };
        let files = inner.git.diff(worktree, run.base_commit).await.map_err(|e| git_err(&e))?;
        lock(&inner.diffs).insert(id.clone(), files.clone());
        Ok(files)
    }

    /// Removes the worktrees, branches and the directory of a task that is not running. Only paths inside the task
    /// root are touched, only for runs that have a row, and symlinks are never followed.
    ///
    /// # Errors
    ///
    /// `OrchError::Forbidden` for a session; `OrchError::NotFound`; `OrchError::NotAllowed` while the task may still
    /// be using its worktree; `OrchError::Store`.
    pub async fn cleanup(&self, id: &TaskId, by: Actor) -> Result<Cleanup, OrchError> {
        if matches!(by, Actor::Session(_)) {
            return Err(OrchError::Forbidden);
        }
        let inner = &self.inner;
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let allowed = [
            TaskState::Draft,
            TaskState::Queued,
            TaskState::Cancelled,
            TaskState::Rejected,
            TaskState::Approved,
        ];
        if !allowed.contains(&row.state) {
            return Err(OrchError::NotAllowed);
        }
        let runs = inner.store.orch().task_runs_of(id).map_err(|e| store_err(&e))?;
        if !runs.is_empty() {
            let project = inner.store.get_project(&row.project).map_err(|e| store_err(&e))?;
            let repo = PathBuf::from(project.ok_or(OrchError::NotFound)?.path);
            for run in &runs {
                inner.remove_run(&repo, run).await;
            }
        }
        lock(&inner.diffs).remove(id);
        let dir_removed = inner.remove_task_dir_of(id)? == Removal::TreeRemoved;
        Ok(Cleanup { runs: runs.len(), dir_removed })
    }
}

impl<G: GitPort, S: SessionSpawner, C: Clock> Drop for TaskService<G, S, C> {
    /// Aborts the run watchers: nothing outlives the service. A run still open stays open in the store; `reconcile`
    /// repairs it at the next start.
    fn drop(&mut self) {
        let handles: Vec<JoinHandle<()>> =
            lock(&self.inner.watchers).drain().map(|(_, handle)| handle).collect();
        for handle in handles {
            handle.abort();
        }
    }
}

/// Lower-case hex SHA-256 of `bytes`; the store keeps only this hash of a prompt.
fn hash_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
