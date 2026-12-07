//! `approve` and `reject` of a task in `review` (CO9), and the [`MergePort`] seam.
//!
//! Security rules:
//! - Only `Actor::User` may approve or reject; the check comes before anything is read or changed.
//! - [`MergePort`] is the only way `approve` touches git, and the merge is the one write into the main worktree. The
//!   source is the branch of the LATEST run (read from its row), never a name from the caller; it must lie in the
//!   `dirigent/task/` namespace and differ from the target.
//! - `approve` and `reject` hold the service's merge lock, so a rejection cannot interleave with a merge and two
//!   approvals do not merge twice. The state is read again inside the lock.
//! - `reject` moves the state first, then removes through `cleanup` (worktree via `GitPort`, path check with
//!   `contained_in` and `symlink_metadata`, branch only in the `dirigent/task/` namespace, symlinks never followed).

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_drivers::ask::Clock;
use dirigent_git::GitError;
use dirigent_store::orch::AuditAction;
use dirigent_types::{Actor, TaskId, TaskState};
use futures::future::BoxFuture;
use serde_json::json;

use super::git_port::GitPort;
use super::service::{TaskService, git_err, store_err};
use super::state::{TaskEvent, state_as_str, transition};
use crate::error::OrchError;
use crate::spawn::SessionSpawner;

/// Every task branch lives under this prefix (`dirigent/task/<task>-<run>`).
const BRANCH_PREFIX: &str = "dirigent/task/";

/// The result of a merge of a task branch into its base branch. This is not `dirigent_types::MergeOutcome`, which is
/// the answer of a forge to a pull request merge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeOutcome {
    /// The branch was merged; nothing is left to resolve.
    Clean,
    /// The merge stopped on these paths and the main worktree was left as it was.
    Conflicts(Vec<String>),
}

/// What `approve` needs from git: merge `source` into `target` in the repository at `repo`. The production
/// implementation is [`super::merge_port::GitMerge`]; tests replace it.
pub trait MergePort: Send + Sync + 'static {
    /// Merges the local branch `source` into the checked-out branch `target` of the main worktree at `repo`.
    fn merge(
        &self,
        repo: PathBuf,
        target: String,
        source: String,
    ) -> BoxFuture<'_, Result<MergeOutcome, GitError>>;
}

/// The error of a transition that another caller took first.
pub(super) fn lost(state: TaskState, event: TaskEvent) -> OrchError {
    OrchError::InvalidTransition { from: state_as_str(state).to_owned(), event: event.name().to_owned() }
}

impl<G: GitPort, S: SessionSpawner, C: Clock> TaskService<G, S, C> {
    /// Sets the merge port `approve` uses. The port is set once; a second call keeps the first.
    #[must_use]
    pub fn with_merge_port(self, port: Arc<dyn MergePort>) -> Self {
        let _ = self.inner.merge.set(port);
        self
    }

    /// Merges the task branch of the latest run into the base branch and moves the task to `approved`. A merge that
    /// stops on conflicts returns [`MergeOutcome::Conflicts`]; the task stays in `review` and nothing is audited.
    ///
    /// # Errors
    ///
    /// `Forbidden` unless `by` is a user; `NotFound` for an unknown task, a task without a run or a missing project;
    /// `InvalidTransition` unless the task is in `review`; `NotAllowed` without a merge port or for a branch name
    /// outside the task namespace; `Git` when the merge fails; `Store`.
    pub async fn approve(&self, id: &TaskId, by: Actor) -> Result<MergeOutcome, OrchError> {
        if !matches!(by, Actor::User(_)) {
            return Err(OrchError::Forbidden);
        }
        let inner = &self.inner;
        let _guard = inner.merge_lock.lock().await;
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        transition(row.state, TaskEvent::Approve)?;
        let port = inner.merge.get().cloned().ok_or(OrchError::NotAllowed)?;
        let run =
            inner.store.orch().latest_task_run(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let source = run.branch.clone();
        let target = row.base_branch.clone();
        let safe = source.starts_with(BRANCH_PREFIX)
            && source != target
            && dirigent_git::paths::check_ref_name(&source).is_ok()
            && dirigent_git::paths::check_ref_name(&target).is_ok();
        if !safe {
            return Err(OrchError::NotAllowed);
        }
        let project =
            inner.store.get_project(&row.project).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        let outcome =
            port.merge(PathBuf::from(project.path), target, source).await.map_err(|e| git_err(&e))?;
        if let MergeOutcome::Conflicts(_) = &outcome {
            return Ok(outcome);
        }
        if inner.advance(id, TaskState::Review, TaskEvent::Approve)?.is_none() {
            return Err(lost(TaskState::Review, TaskEvent::Approve));
        }
        let payload = json!({ "task": id.as_str(), "run": run.id.as_str(), "branch": run.branch });
        inner.audit(by, AuditAction::Approved, id.as_str(), &payload);
        Ok(outcome)
    }

    /// Rejects a task in `review`: the state becomes `rejected`, then its worktrees, branches and directory are
    /// removed as `cleanup` does (nothing outside `<home>/tasks`, no symlink followed).
    ///
    /// # Errors
    ///
    /// `Forbidden` unless `by` is a user; `NotFound`; `InvalidTransition` unless the task is in `review`; `Store`.
    /// A removal that fails inside `cleanup` is logged there and leaves the task `rejected`.
    pub async fn reject(&self, id: &TaskId, by: Actor) -> Result<(), OrchError> {
        if !matches!(by, Actor::User(_)) {
            return Err(OrchError::Forbidden);
        }
        let inner = &self.inner;
        let _guard = inner.merge_lock.lock().await;
        let row = inner.store.orch().task_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        if inner.advance(id, row.state, TaskEvent::Reject)?.is_none() {
            return Err(lost(row.state, TaskEvent::Reject));
        }
        inner.audit(by.clone(), AuditAction::Rejected, id.as_str(), &json!({ "task": id.as_str() }));
        self.cleanup(id, by).await.map(|_| ())
    }
}
