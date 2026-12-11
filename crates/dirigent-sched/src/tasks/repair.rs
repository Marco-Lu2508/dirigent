//! Removal of a run's files and crash reconciliation (CO6).
//!
//! Rules: nothing is removed without a database row (a run row, or the task row for its directory); every target goes
//! through `paths::resolve_removal` (canonical, strictly inside `<home>/tasks`, symlinks not followed); a branch is
//! deleted only when its name is in the `dirigent/task/` namespace; a halted task keeps its worktree.

use std::path::{Path, PathBuf};

use dirigent_drivers::ask::Clock;
use dirigent_store::orch::{AuditAction, TaskRunRow};
use dirigent_types::{Actor, SessionId, TaskId, TaskRunId, TaskState};
use serde_json::json;

use super::git_port::GitPort;
use super::paths::{self, Removal, Resolved};
use super::service::{Inner, TaskService, store_err};
use super::state::TaskEvent;
use crate::error::OrchError;
use crate::spawn::{SessionSpawner, StopReason};

/// What `reconcile` did to one run row a crash left open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunRepair {
    /// The row was marked `interrupted` and its task moved to `failed` (when it was running; a halted task
    /// stays `halted`). The worktree, if any, was left on disk. `session` is the run's session when the row
    /// recorded one: a restarted process must stop it, because a reattached session would otherwise keep
    /// writing into the worktree of a task already marked failed.
    MarkedInterrupted {
        /// The run.
        run: TaskRunId,
        /// The task.
        task: TaskId,
        /// Whether the worktree directory exists.
        worktree_present: bool,
        /// The session of the run, when the row recorded one.
        session: Option<SessionId>,
    },
    /// The row names a path outside the task root. It was marked `interrupted`; nothing was touched.
    PathRefused {
        /// The run.
        run: TaskRunId,
        /// The task.
        task: TaskId,
    },
}

impl<G: GitPort, S: SessionSpawner, C: Clock> Inner<G, S, C> {
    /// Removes the worktree, the files and the branch of one run row. Failures are logged: a leftover is better than
    /// an abort, and the row stays.
    pub(super) async fn remove_run(&self, repo: &Path, run: &TaskRunRow) {
        let root = paths::task_root(&self.config.home);
        let target = PathBuf::from(&run.worktree_path);
        match paths::resolve_removal(&root, &target) {
            Ok(Resolved::Tree(path)) => {
                if let Err(error) = self.git.worktree_remove(repo.to_path_buf(), path.clone(), true).await {
                    tracing::debug!(run = run.id.as_str(), %error, "git did not remove the worktree");
                }
                if let Err(error) = paths::remove_task_dir(&root, &path) {
                    tracing::warn!(run = run.id.as_str(), %error, "removing the worktree directory failed");
                }
            }
            Ok(Resolved::Link(_)) => {
                if let Err(error) = paths::remove_task_dir(&root, &target) {
                    tracing::warn!(run = run.id.as_str(), %error, "removing the worktree link failed");
                }
            }
            Ok(Resolved::Absent) => {}
            Err(error) => tracing::warn!(run = run.id.as_str(), %error, "worktree path refused"),
        }
        if run.branch.starts_with("dirigent/task/")
            && let Err(error) = self.git.delete_branch(repo.to_path_buf(), run.branch.clone()).await
        {
            tracing::debug!(run = run.id.as_str(), %error, "the task branch was not deleted");
        }
    }

    /// Removes `<home>/tasks/<task_id>` (the caller checked that the task row exists).
    pub(super) fn remove_task_dir_of(&self, task: &TaskId) -> Result<Removal, OrchError> {
        let component = paths::check_component(task.as_str(), "task id")?;
        let root = paths::task_root(&self.config.home);
        Ok(paths::remove_task_dir(&root, &root.join(component))?)
    }
}

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// Repairs the runs a crash left open: a run row without an end time is marked `interrupted`; when its task is
    /// still `running` or `needs_input` the task goes to `failed`. A run of a `halted` task is marked too (its
    /// task stays `halted` and its worktree stays on disk for the resume — ending the row does not touch either).
    /// Nothing is deleted: not the worktree, not the branch. Each repair carries the run's session so the caller
    /// stops it ([`TaskService::reconcile_and_stop`] does both).
    ///
    /// # Errors
    ///
    /// `OrchError::Store` when the rows cannot be read; a row that cannot be repaired is logged and skipped.
    pub fn reconcile(&self) -> Result<Vec<RunRepair>, OrchError> {
        let inner = &self.inner;
        let root = paths::task_root(&inner.config.home);
        let mut repairs = Vec::new();
        for run in inner.store.orch().open_task_runs().map_err(|e| store_err(&e))? {
            let task_state = inner.store.orch().task_row(&run.task).ok().flatten().map(|row| row.state);
            let present = match paths::resolve_removal(&root, Path::new(&run.worktree_path)) {
                Ok(Resolved::Tree(_) | Resolved::Link(_)) => Some(true),
                Ok(Resolved::Absent) => Some(false),
                Err(_) => None,
            };
            let now = inner.clock.now_ms();
            match inner.store.orch().end_task_run(&run.id, "interrupted", now) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(run = run.id.as_str(), %error, "marking a run interrupted failed");
                    continue;
                }
            }
            if let Some(state @ (TaskState::Running | TaskState::NeedsInput)) = task_state
                && let Err(error) = inner.advance(&run.task, state, TaskEvent::Failed)
            {
                tracing::warn!(task = run.task.as_str(), %error, "moving the task to failed failed");
            }
            let payload = json!({ "run": run.id.as_str(), "worktree_present": present == Some(true) });
            inner.audit(Actor::System, AuditAction::Interrupted, run.task.as_str(), &payload);
            repairs.push(match present {
                Some(worktree_present) => RunRepair::MarkedInterrupted {
                    run: run.id,
                    task: run.task,
                    worktree_present,
                    session: run.session.clone(),
                },
                None => RunRepair::PathRefused { run: run.id, task: run.task },
            });
        }
        Ok(repairs)
    }

    /// [`Self::reconcile`] plus stopping every session the repaired runs recorded. A session reattached after
    /// the restart would otherwise keep writing into a worktree whose task is already `failed` (or whose run
    /// is already ended), unsupervised. Stop failures are logged; the row stays honestly ended either way.
    ///
    /// # Errors
    ///
    /// `OrchError::Store` when the rows cannot be read.
    pub async fn reconcile_and_stop(&self) -> Result<Vec<RunRepair>, OrchError> {
        let repairs = self.reconcile()?;
        for repair in &repairs {
            let RunRepair::MarkedInterrupted { session: Some(session), run, .. } = repair else { continue };
            if let Err(error) = self.inner.spawner.stop(session.clone(), StopReason::Halt).await {
                tracing::warn!(
                    run = run.as_str(),
                    code = error.code(),
                    "stopping a reconciled run's session failed"
                );
            }
        }
        Ok(repairs)
    }
}
