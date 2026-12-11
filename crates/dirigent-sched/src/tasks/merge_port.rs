//! [`GitMerge`]: the [`MergePort`] over the merge function of `dirigent-git` (`Repo::merge`, GIT4). No shell, no
//! command line is built here: branch names travel as one argv element behind `--end-of-options` inside the crate.
//!
//! The merge runs in the main worktree and changes the checked-out branch, so three things are checked first: both
//! names pass `check_ref_name`, the main worktree is on the target branch (a checkout is never done for the user),
//! and the task branch exists locally. The source is merged as the full ref `refs/heads/<branch>`, so a tag of the
//! same name cannot take its place. A merge that stops on conflicts is aborted: the main worktree stays as it was
//! and the paths are returned.

use std::path::PathBuf;
use std::sync::Arc;

use dirigent_git::GitError;
use dirigent_git::operation::MergeSpec;
use dirigent_git::paths::check_ref_name;
use dirigent_git::repo::Repo;
use dirigent_git::runner::GitRunner;
use dirigent_types::git::{GitAuthor, OperationKind};
use futures::future::BoxFuture;

use super::review::{MergeOutcome, MergePort};

/// The production [`MergePort`] over a shared [`GitRunner`].
#[derive(Clone)]
pub struct GitMerge {
    runner: Arc<GitRunner>,
    author: Option<GitAuthor>,
}

impl GitMerge {
    /// A port whose every call goes through `runner`. Without an author a repository that has no git identity
    /// refuses the merge commit.
    #[must_use]
    pub fn new(runner: Arc<GitRunner>) -> Self {
        Self { runner, author: None }
    }

    /// The identity used for the merge commit when the repository has none.
    #[must_use]
    pub fn with_author(mut self, author: GitAuthor) -> Self {
        self.author = Some(author);
        self
    }
}

impl MergePort for GitMerge {
    fn merge(
        &self,
        repo: PathBuf,
        target: String,
        source: String,
    ) -> BoxFuture<'_, Result<MergeOutcome, GitError>> {
        Box::pin(async move {
            check_ref_name(&target)?;
            check_ref_name(&source)?;
            let repo = Repo::open(&self.runner, &repo).await?;
            // The approve-merge runs in the main worktree with no trust prompt: a repository whose
            // effective configuration can run programs (filter, merge driver, signing program, …)
            // is refused instead of running them unseen.
            repo.ensure_no_risky_config().await?;
            let branches = repo.branches().await?;
            if branches.current.as_deref() != Some(target.as_str()) {
                return Err(GitError::InvalidInput("the main worktree is not on the base branch".to_owned()));
            }
            if !branches.local.iter().any(|branch| branch.name == source) {
                return Err(GitError::InvalidInput("the task branch does not exist".to_owned()));
            }
            let spec = MergeSpec { rev: format!("refs/heads/{source}"), no_ff: true, squash: false };
            let result = repo.merge(&spec, self.author.as_ref()).await?;
            if result.completed {
                return Ok(MergeOutcome::Clean);
            }
            if let Err(error) = repo.abort(OperationKind::Merge).await {
                tracing::warn!(%error, "aborting the stopped merge failed; the main worktree needs a look");
            }
            Ok(MergeOutcome::Conflicts(result.conflicts))
        })
    }
}
