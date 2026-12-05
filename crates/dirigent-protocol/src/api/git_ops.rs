//! Request and response bodies of the git commit, history, branch, stash, worktree, operation and conflict routes.
//! The first half of the git bodies (status, diff, blob, staging, discard) is in [`super::git`].

use dirigent_types::{AgentId, CommitInfo, RepoStatus};
use serde::{Deserialize, Serialize};

use super::git::RepoRef;

/// Body of [`crate::routes::GIT_COMMIT`]. `paths` empty commits the index as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Commit message, 1 to 20,000 characters without NUL.
    pub message: String,
    /// Paths to commit (stages them first); at most 500.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Replace the last commit instead of adding one.
    #[serde(default)]
    pub amend: bool,
    /// Allow a commit with no changes.
    #[serde(default)]
    pub allow_empty: bool,
    /// Add a `Signed-off-by` trailer.
    #[serde(default)]
    pub signoff: bool,
}

/// Response of [`crate::routes::GIT_COMMIT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitResponse {
    /// Object id of the new commit.
    pub oid: String,
    /// Number of files the commit changed.
    pub committed_files: u32,
    /// The status after the commit.
    pub status: RepoStatus,
}

/// Body of [`crate::routes::GIT_COMMIT_MESSAGE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitMessageRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Files the message describes; empty means the staged changes.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Agent that writes the message; `None` uses the setting.
    #[serde(default)]
    pub agent_id: Option<AgentId>,
    /// Client-chosen id, 8 to 64 ASCII alphanumerics or `-`, used to cancel the run.
    pub request_id: String,
}

/// Response of [`crate::routes::GIT_COMMIT_MESSAGE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitMessageResponse {
    /// The proposed commit message.
    pub message: String,
    /// Files whose diff was cut to fit the prompt.
    pub truncated_files: Vec<String>,
}

/// Body of [`crate::routes::GIT_COMMIT_MESSAGE_CANCEL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitMessageCancel {
    /// The `request_id` of the generation to cancel.
    pub request_id: String,
}

/// Body of [`crate::routes::GIT_LOG`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitLogRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Revision to start from; `None` is `HEAD`.
    #[serde(default)]
    pub rev: Option<String>,
    /// Only commits that touch this path.
    #[serde(default)]
    pub path: Option<String>,
    /// Only commits whose author matches this text.
    #[serde(default)]
    pub author: Option<String>,
    /// Commits to skip, at most 1,000,000.
    #[serde(default)]
    pub offset: u32,
    /// Commits to return, 1 to 200.
    pub limit: u32,
}

/// Body of the commands that name one revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRevRequest {
    /// The repository.
    pub repo: RepoRef,
    /// The revision, checked by `check_rev`.
    pub rev: String,
}

/// How a reset treats the index and the working tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResetMode {
    /// Move `HEAD` only.
    Soft,
    /// Move `HEAD` and reset the index.
    Mixed,
    /// Move `HEAD`, the index and the working tree. Destructive: needs `confirm`.
    Hard,
}

/// Body of [`crate::routes::GIT_RESET`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitResetRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Revision to reset to.
    pub rev: String,
    /// How far the reset goes.
    pub mode: ResetMode,
    /// Required for a hard reset that would lose changes; without it the response only previews.
    #[serde(default)]
    pub confirm: bool,
}

/// Response of [`crate::routes::GIT_RESET`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitResetResponse {
    /// False when the request was a preview.
    pub performed: bool,
    /// Files whose changes were or would be lost.
    pub lost_files: Vec<String>,
    /// Commits that were or would be left unreachable from the branch.
    pub lost_commits: Vec<CommitInfo>,
    /// The status after the reset; `None` for a preview.
    pub status: Option<RepoStatus>,
}

/// Body of [`crate::routes::GIT_BRANCH_CREATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranchCreateRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Name of the new branch, checked by `check_ref_name`.
    pub name: String,
    /// Commit to start from; `None` is `HEAD`.
    #[serde(default)]
    pub start: Option<String>,
    /// Switch to the new branch after creating it.
    #[serde(default)]
    pub checkout: bool,
}

/// Body of [`crate::routes::GIT_CHECKOUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCheckoutRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Branch or revision to switch to.
    pub target: String,
    /// Stash local changes before switching and leave them stashed.
    #[serde(default)]
    pub stash_first: bool,
}

/// Response of [`crate::routes::GIT_CHECKOUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCheckoutResponse {
    /// The status after the checkout.
    pub status: RepoStatus,
    /// Set when the branch is checked out in another worktree: no switch happened, this is that worktree.
    pub worktree_path: Option<String>,
}

/// Body of [`crate::routes::GIT_BRANCH_DELETE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranchDeleteRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Branch to delete.
    pub name: String,
    /// Delete even when the branch has commits that are not merged.
    #[serde(default)]
    pub force: bool,
    /// Required to delete; without it the response previews.
    #[serde(default)]
    pub confirm: bool,
}

/// Response of [`crate::routes::GIT_BRANCH_DELETE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranchDeleteResponse {
    /// False when the request was a preview or was refused.
    pub performed: bool,
    /// Commits only the deleted branch reaches.
    pub unmerged_commits: Vec<CommitInfo>,
}
