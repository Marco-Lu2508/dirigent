//! The git seam of the task service (CO6). [`GitPort`] is what the runner needs from git; [`RealGit`] wraps the GIT12
//! functions of `dirigent-git` (`branches`, `worktree_add`, `worktree_dirty_files`, `worktree_remove`, `delete_branch`,
//! `diff_files`). Every value that comes from a task (branch, path, revision) travels as one argv element inside
//! `dirigent-git`; this module builds no command line.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use dirigent_git::repo::Repo;
use dirigent_git::runner::GitRunner;
use dirigent_git::worktree::WorktreeAddSpec;
use dirigent_git::{GitError, diff::DiffQuery};
use dirigent_types::diff::{DiffFileEntry, DiffFiles};
use dirigent_types::git::DiffScope;
use futures::future::BoxFuture;

/// What the task runner needs from git. The production implementation is [`RealGit`]; tests wrap it or replace it.
pub trait GitPort: Send + Sync + 'static {
    /// The commit the local branch `branch` of the repository at `repo` points to.
    fn base_commit(&self, repo: PathBuf, branch: String) -> BoxFuture<'_, Result<String, GitError>>;

    /// Adds a linked worktree as described by `spec` to the repository at `repo`.
    fn worktree_add(&self, repo: PathBuf, spec: WorktreeAddSpec) -> BoxFuture<'_, Result<(), GitError>>;

    /// Changed and untracked files of the linked worktree `path`.
    fn worktree_dirty_files(
        &self,
        repo: PathBuf,
        path: PathBuf,
    ) -> BoxFuture<'_, Result<Vec<String>, GitError>>;

    /// Removes the linked worktree `path`.
    fn worktree_remove(
        &self,
        repo: PathBuf,
        path: PathBuf,
        force: bool,
    ) -> BoxFuture<'_, Result<(), GitError>>;

    /// Deletes the local branch `branch` (forced).
    fn delete_branch(&self, repo: PathBuf, branch: String) -> BoxFuture<'_, Result<(), GitError>>;

    /// The files the worktree `worktree` changed against `base_commit`: commits made since, staged and unstaged
    /// changes and new files.
    fn diff(&self, worktree: PathBuf, base_commit: String) -> BoxFuture<'_, Result<DiffFiles, GitError>>;
}

/// The production [`GitPort`] over a shared [`GitRunner`].
#[derive(Clone)]
pub struct RealGit {
    runner: Arc<GitRunner>,
}

impl RealGit {
    /// A port whose every call goes through `runner`.
    #[must_use]
    pub fn new(runner: Arc<GitRunner>) -> Self {
        Self { runner }
    }

    async fn open(&self, root: &std::path::Path) -> Result<Repo, GitError> {
        Repo::open(&self.runner, root).await
    }

    /// Opens `root` for a write: refused while its effective configuration can run programs. The
    /// orchestration ports have no server trust store, so a worktree add/remove or a forced branch
    /// delete on such a repository does not run at all instead of running its filters or hooks unseen.
    async fn open_for_write(&self, root: &std::path::Path) -> Result<Repo, GitError> {
        let repo = self.open(root).await?;
        repo.ensure_no_risky_config().await?;
        Ok(repo)
    }
}

impl GitPort for RealGit {
    fn base_commit(&self, repo: PathBuf, branch: String) -> BoxFuture<'_, Result<String, GitError>> {
        Box::pin(async move {
            let list = self.open(&repo).await?.branches().await?;
            list.local
                .into_iter()
                .find(|b| b.name == branch)
                .map(|b| b.oid)
                .ok_or_else(|| GitError::InvalidInput("base branch does not exist".to_owned()))
        })
    }

    fn worktree_add(&self, repo: PathBuf, spec: WorktreeAddSpec) -> BoxFuture<'_, Result<(), GitError>> {
        Box::pin(async move { self.open_for_write(&repo).await?.worktree_add(&spec).await.map(|_| ()) })
    }

    fn worktree_dirty_files(
        &self,
        repo: PathBuf,
        path: PathBuf,
    ) -> BoxFuture<'_, Result<Vec<String>, GitError>> {
        Box::pin(async move { self.open(&repo).await?.worktree_dirty_files(&path).await })
    }

    fn worktree_remove(
        &self,
        repo: PathBuf,
        path: PathBuf,
        force: bool,
    ) -> BoxFuture<'_, Result<(), GitError>> {
        Box::pin(async move { self.open_for_write(&repo).await?.worktree_remove(&path, force).await })
    }

    fn delete_branch(&self, repo: PathBuf, branch: String) -> BoxFuture<'_, Result<(), GitError>> {
        Box::pin(async move { self.open_for_write(&repo).await?.delete_branch(&branch, true).await })
    }

    fn diff(&self, worktree: PathBuf, base_commit: String) -> BoxFuture<'_, Result<DiffFiles, GitError>> {
        Box::pin(async move {
            let repo = self.open(&worktree).await?;
            let query = DiffQuery::default();
            let scopes = [
                DiffScope::Range { from: base_commit, to: "HEAD".to_owned() },
                DiffScope::Staged,
                DiffScope::WorkTree,
            ];
            let mut by_path: BTreeMap<String, DiffFileEntry> = BTreeMap::new();
            let mut truncated = false;
            for scope in &scopes {
                let part = repo.diff_files(scope, &query).await?;
                truncated |= part.truncated;
                for file in part.files {
                    by_path.entry(file.path.clone()).or_insert(file);
                }
            }
            let files: Vec<DiffFileEntry> = by_path.into_values().collect();
            let total_additions = files.iter().fold(0u32, |sum, f| sum.saturating_add(f.additions));
            let total_deletions = files.iter().fold(0u32, |sum, f| sum.saturating_add(f.deletions));
            Ok(DiffFiles { files, truncated, total_additions, total_deletions })
        })
    }
}
