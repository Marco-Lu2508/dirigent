//! `TaskService::run` (CO6): the run sequence with each side effect recorded before the next.
//!
//! Order: pre-checks that change nothing (halt, actor, prompt, project, submit, sandbox, base commit), then the
//! compare-and-set `queued -> running`, then (1) the `task_runs` row with worktree path, branch and base commit,
//! (2) the worktree, (3) the session with `cwd` = the worktree, (4) the session id in the row, (5) the `created`
//! audit entry. A failure after the state change removes what was created, ends the row `failed` and moves the task
//! to `failed`.

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_drivers::ask::Clock;
use dirigent_git::worktree::WorktreeAddSpec;
use dirigent_store::orch::{AuditAction, NewTaskRun, TaskRunRow};
use dirigent_types::{Actor, Origin, SandboxPolicy, SessionId, TaskId, TaskRunId, TaskState};
use serde_json::json;
use tokio::task::JoinHandle;

use super::git_port::GitPort;
use super::paths;
use super::service::{Inner, TaskService, git_err, lock, store_err};
use super::state::{TaskEvent, state_as_str, transition};
use super::watch::{RunCtx, watch};
use crate::error::OrchError;
use crate::spawn::{SessionSpawner, SessionSpec, StopReason};

/// The id a task run uses as the parent of its session: tasks have no parent session, and the spawner contract needs
/// one. It never names a real session, so the delegation guard ends its chain walk there.
fn synthetic_parent(task: &TaskId) -> SessionId {
    SessionId::new(format!("task:{}", task.as_str()))
}

fn lost(state: TaskState, event: TaskEvent) -> OrchError {
    OrchError::InvalidTransition { from: state_as_str(state).to_owned(), event: event.name().to_owned() }
}

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// Starts a run of the task: a worktree under `<home>/tasks/<task>/<run>` on branch
    /// `dirigent/task/<task>-<run>`, and an agent session in it. Returns as soon as the session exists.
    ///
    /// A user may run a `draft`, `failed` or `budget_exceeded` task (it is submitted first); the system may run only
    /// a `queued` task; a session may not run tasks.
    ///
    /// # Errors
    ///
    /// `Halted`, `Forbidden`, `NotFound`, `InvalidTransition` (also when another call started the run first),
    /// `NotAllowed` (the task has no stored prompt: a task made from a forge item), `SandboxUnavailable` (the task
    /// is left `queued`, nothing was created), `Git`, `Spawn` and `Store`.
    pub async fn run(&self, id: &TaskId, by: Actor) -> Result<TaskRunId, OrchError> {
        let inner = &self.inner;
        if inner.halt.is_engaged() {
            return Err(OrchError::Halted);
        }
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        match (&by, row.state) {
            (Actor::Session(_), _) | (Actor::System, TaskState::Draft | TaskState::Failed) => {
                return Err(OrchError::Forbidden);
            }
            (Actor::System, state) if state != TaskState::Queued => return Err(OrchError::Forbidden),
            _ => {}
        }
        let mut state = row.state;
        if !matches!(
            state,
            TaskState::Draft | TaskState::Failed | TaskState::BudgetExceeded | TaskState::Queued
        ) {
            transition(state, TaskEvent::Start)?;
            return Err(OrchError::NotAllowed);
        }
        if row.prompt.trim().is_empty() {
            tracing::warn!(task = id.as_str(), "the task has no stored prompt; create the task again");
            return Err(OrchError::NotAllowed);
        }
        let prompt = row.prompt.clone();
        let project =
            inner.store.get_project(&row.project).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let repo = PathBuf::from(&project.path);
        if state != TaskState::Queued {
            inner.advance(id, state, TaskEvent::Submit)?.ok_or_else(|| lost(state, TaskEvent::Submit))?;
            state = TaskState::Queued;
        }
        if row.sandbox == SandboxPolicy::Required && !inner.sandbox.engine_available() {
            return Err(OrchError::SandboxUnavailable);
        }
        let base_commit =
            inner.git.base_commit(repo.clone(), row.base_branch.clone()).await.map_err(|e| git_err(&e))?;
        inner.advance(id, state, TaskEvent::Start)?.ok_or_else(|| lost(state, TaskEvent::Start))?;

        let run_id = TaskRunId::new(uuid::Uuid::new_v4().to_string());
        let started = self.start_run(id, &run_id, &repo, &base_commit, &prompt, &row, &by).await;
        match started {
            Ok(()) => Ok(run_id),
            Err((error, run)) => {
                inner.abort_start(&repo, id, run, &error).await;
                Err(error)
            }
        }
    }

    /// Steps (1) to (5). On error the run row and the session that exist so far come back for the clean-up.
    #[allow(clippy::too_many_arguments, clippy::result_large_err)] // the error carries what the clean-up needs
    async fn start_run(
        &self,
        id: &TaskId,
        run_id: &TaskRunId,
        repo: &std::path::Path,
        base_commit: &str,
        prompt: &str,
        row: &dirigent_store::orch::TaskRow,
        by: &Actor,
    ) -> Result<(), (OrchError, Option<(TaskRunRow, Option<SessionId>)>)> {
        let inner = &self.inner;
        let fail = |error: OrchError| (error, None);
        let (home, _task_dir) = paths::ensure_task_dir(&inner.config.home, id).map_err(|e| fail(e.into()))?;
        let worktree = paths::task_worktree_path(&home, id, run_id).map_err(|e| fail(e.into()))?;
        let branch = paths::task_branch(id, run_id).map_err(|e| fail(e.into()))?;
        let worktree_text = worktree.to_str().ok_or_else(|| fail(OrchError::NotAllowed))?.to_owned();
        let started_at_ms = inner.clock.now_ms();
        let new = NewTaskRun {
            id: run_id.clone(),
            task: id.clone(),
            worktree_path: worktree_text.clone(),
            branch: branch.clone(),
            base_commit: base_commit.to_owned(),
            started_at_ms,
        };
        inner.store.orch().insert_task_run(&new).map_err(|e| fail(store_err(&e)))?;
        let run_row = TaskRunRow {
            id: run_id.clone(),
            task: id.clone(),
            session: None,
            worktree_path: worktree_text.clone(),
            branch: branch.clone(),
            base_commit: base_commit.to_owned(),
            started_at_ms,
            ended_at_ms: None,
            outcome: None,
        };
        let with = |error: OrchError, session: Option<SessionId>| (error, Some((run_row.clone(), session)));
        let add = WorktreeAddSpec {
            branch: branch.clone(),
            new_branch: true,
            start: Some(base_commit.to_owned()),
            path: worktree.clone(),
        };
        inner.git.worktree_add(repo.to_path_buf(), add).await.map_err(|e| with(git_err(&e), None))?;
        let spec = SessionSpec {
            origin: Origin::Task { task_id: id.clone(), run_id: run_id.clone() },
            parent: synthetic_parent(id),
            target: inner.config.agent.clone(),
            prompt: prompt.to_owned(),
            budget: row.budget,
            ask: row.ask,
            sandbox: row.sandbox,
            cwd: Some(worktree_text),
        };
        let session = inner.spawner.spawn(spec).await.map_err(|e| with(e.into(), None))?;
        let stored = inner.store.orch().set_run_session(run_id, &session);
        stored.map_err(|e| with(store_err(&e), Some(session.clone())))?;
        let events = inner
            .spawner
            .subscribe(session.clone())
            .await
            .map_err(|e| with(e.into(), Some(session.clone())))?;
        inner.meter.open(run_id, row.budget);
        let payload = json!({ "task": id.as_str(), "run": run_id.as_str(), "branch": branch });
        inner.audit(by.clone(), AuditAction::Created, run_id.as_str(), &payload);
        let ctx = RunCtx {
            task: id.clone(),
            run: run_id.clone(),
            session,
            worktree,
            base_commit: base_commit.to_owned(),
            budget: row.budget,
        };
        let mut watchers = lock(&inner.watchers);
        let handle: JoinHandle<()> = tokio::spawn(watch(Arc::clone(inner), ctx, events));
        watchers.insert(run_id.clone(), handle);
        Ok(())
    }
}

impl<G: GitPort, S: SessionSpawner, C: Clock> Inner<G, S, C> {
    /// Undoes a start that failed after the task was `running`: stops the session, removes the worktree and branch,
    /// ends the row `failed` and moves the task to `failed`.
    async fn abort_start(
        &self,
        repo: &std::path::Path,
        task: &TaskId,
        run: Option<(TaskRunRow, Option<SessionId>)>,
        error: &OrchError,
    ) {
        let code = match error {
            OrchError::SandboxUnavailable => "sandbox_unavailable",
            OrchError::Git(_) => "git_failed",
            OrchError::Spawn(_) => "spawn_failed",
            _ => "start_failed",
        };
        if let Some((row, session)) = &run {
            if let Some(session) = session
                && let Err(stop) = self.spawner.stop(session.clone(), StopReason::User).await
            {
                tracing::warn!(
                    task = task.as_str(),
                    code = stop.code(),
                    "stopping a session of a failed start failed"
                );
            }
            self.remove_run(repo, row).await;
            if let Err(e) = self.store.orch().end_task_run(&row.id, "failed", self.clock.now_ms()) {
                tracing::warn!(task = task.as_str(), error = %e, "ending the run row failed");
            }
        }
        if let Err(e) = self.advance(task, TaskState::Running, TaskEvent::Failed) {
            tracing::warn!(task = task.as_str(), error = %e, "moving the task to failed failed");
        }
        self.audit(Actor::System, AuditAction::Failed, task.as_str(), &json!({ "code": code }));
    }
}
