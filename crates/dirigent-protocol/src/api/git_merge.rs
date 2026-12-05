//! Request and response bodies of the merge, rebase, operation and conflict routes.

use dirigent_types::{ConflictFile, ConflictSide, OperationKind, RepoStatus};
use serde::{Deserialize, Serialize};

use super::git::RepoRef;

/// Body of [`crate::routes::GIT_MERGE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitMergeRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Revision to merge into `HEAD`.
    pub rev: String,
    /// Always create a merge commit, even when a fast-forward is possible.
    #[serde(default)]
    pub no_ff: bool,
    /// Squash the merged commits into one staged change instead of committing.
    #[serde(default)]
    pub squash: bool,
}

/// Body of [`crate::routes::GIT_REBASE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRebaseRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Revision to rebase `HEAD` onto.
    pub onto: String,
}

/// Body of [`crate::routes::GIT_ABORT`] and [`crate::routes::GIT_CONTINUE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitOperationRef {
    /// The repository.
    pub repo: RepoRef,
    /// The operation to abort or continue.
    pub operation: OperationKind,
}

/// Response of the commands that run or continue a merge or rebase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitOperationResponse {
    /// True when the operation finished; false when it stopped with conflicts.
    pub completed: bool,
    /// The files still in conflict.
    pub conflicts: Vec<ConflictFile>,
    /// Message from git, safe to show.
    pub message: String,
    /// The status after the command.
    pub status: RepoStatus,
}

/// Body of [`crate::routes::GIT_CONFLICT_MODEL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitConflictRef {
    /// The repository.
    pub repo: RepoRef,
    /// The conflicted path.
    pub path: String,
}

/// Body of [`crate::routes::GIT_CONFLICT_RESOLVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitConflictResolveRequest {
    /// The repository.
    pub repo: RepoRef,
    /// The conflicted path.
    pub path: String,
    /// `ConflictModel.token` the user resolved against; a mismatch is `409 conflict`.
    pub token: String,
    /// The full resolved file content, at most 20 MiB.
    pub text: String,
}

/// Body of [`crate::routes::GIT_CONFLICT_SIDE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitConflictSideRequest {
    /// The repository.
    pub repo: RepoRef,
    /// The conflicted path.
    pub path: String,
    /// Which whole side to take.
    pub side: ConflictSide,
}
