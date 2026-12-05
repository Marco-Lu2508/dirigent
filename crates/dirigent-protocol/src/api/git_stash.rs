//! Request and response bodies of the stash and worktree routes.

use dirigent_types::{ProjectId, StashEntry};
use serde::{Deserialize, Serialize};

use super::git::RepoRef;

/// Body of [`crate::routes::GIT_STASH_PUSH`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStashPushRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Stash message, 1 to 20,000 characters without NUL; `None` lets git write one.
    #[serde(default)]
    pub message: Option<String>,
    /// Also stash untracked files.
    #[serde(default)]
    pub include_untracked: bool,
    /// Leave the index as it is after stashing.
    #[serde(default)]
    pub keep_index: bool,
}

/// Body of [`crate::routes::GIT_STASH_APPLY`] and [`crate::routes::GIT_STASH_POP`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStashRefRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Position of the stash entry, 0 is the newest.
    pub index: u32,
}

/// Body of [`crate::routes::GIT_STASH_DROP`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStashDropRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Position of the stash entry to drop.
    pub index: u32,
    /// Required to drop; without it the response previews.
    #[serde(default)]
    pub confirm: bool,
}

/// Body of the destructive commands that only need confirmation (stash clear).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitConfirmRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Required to perform the command; without it the response previews.
    #[serde(default)]
    pub confirm: bool,
}

/// Response of the stash drop and clear routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStashDropResponse {
    /// False when the request was a preview.
    pub performed: bool,
    /// The stash entries that were or would be dropped.
    pub entries: Vec<StashEntry>,
}

/// Body of [`crate::routes::GIT_WORKTREE_ADD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorktreeAddRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Branch to check out in the new worktree, checked by `check_ref_name` when `new_branch` is set.
    pub branch: String,
    /// Create the branch from `start` first.
    #[serde(default)]
    pub new_branch: bool,
    /// Commit to start a new branch from; `None` is `HEAD`.
    #[serde(default)]
    pub start: Option<String>,
    /// Folder of the new worktree; `None` uses the default sibling folder.
    #[serde(default)]
    pub path: Option<String>,
}

/// Body of the worktree routes that name one worktree (open).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorktreeRef {
    /// The repository.
    pub repo: RepoRef,
    /// Absolute path of the worktree, as listed by [`crate::routes::GIT_WORKTREES`].
    pub path: String,
}

/// Body of [`crate::routes::GIT_WORKTREE_REMOVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorktreeRemoveRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Absolute path of the worktree to remove.
    pub path: String,
    /// Remove even when the worktree has changes.
    #[serde(default)]
    pub force: bool,
    /// Required to remove; without it the response previews.
    #[serde(default)]
    pub confirm: bool,
}

/// Response of [`crate::routes::GIT_WORKTREE_REMOVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitWorktreeRemoveResponse {
    /// False when the request was a preview or was refused.
    pub performed: bool,
    /// Changed files that block the removal without `force`.
    pub dirty_files: Vec<String>,
    /// Project that was unregistered with the worktree, when there was one.
    pub removed_project: Option<ProjectId>,
}
