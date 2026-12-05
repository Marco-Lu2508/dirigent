//! Request and response bodies of the git routes (`routes/git.rs`). Every body derives `Debug, Clone, PartialEq, Eq,
//! Serialize, Deserialize`. Behavioural limits (path counts, message length, `check_rel_path`) are enforced by the
//! server; the field docs name them.

use dirigent_types::{BlobRev, DiffScope, ProjectId, RepoStatus, SessionId};
use serde::{Deserialize, Serialize};

/// Which repository a git command acts on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RepoRef {
    /// The repository of a registered project.
    Project {
        /// The project.
        project_id: ProjectId,
        /// Linked worktree of the project to act on; `None` is the project's own folder.
        worktree: Option<String>,
    },
    /// The repository of a session's working directory.
    Session {
        /// The session.
        session_id: SessionId,
        /// Linked worktree to act on; `None` is the session's own folder.
        worktree: Option<String>,
    },
}

/// Body of a command that only names a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRepoRequest {
    /// The repository.
    pub repo: RepoRef,
}

/// Body of [`crate::routes::GIT_INIT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitInitRequest {
    /// The folder to initialise.
    pub repo: RepoRef,
    /// Name of the first branch; `None` uses git's default.
    #[serde(default)]
    pub initial_branch: Option<String>,
}

/// Body of [`crate::routes::GIT_STATUS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatusRequest {
    /// The repository.
    pub repo: RepoRef,
    /// List every untracked file instead of collapsing untracked folders.
    #[serde(default)]
    pub all_untracked: bool,
}

/// Response of the status-returning routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatusResponse {
    /// The repository status after the command.
    pub status: RepoStatus,
}

/// Response of [`crate::routes::GIT_INFO`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitInfoResponse {
    /// Whether a `git` executable was found.
    pub installed: bool,
    /// Version reported by `git --version`, when it ran.
    pub version: Option<String>,
    /// True when the installed version is older than `min_version`.
    pub too_old: bool,
    /// The oldest supported git version.
    pub min_version: String,
}

/// Body of [`crate::routes::GIT_DIFF_FILES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffFilesRequest {
    /// The repository.
    pub repo: RepoRef,
    /// What to compare.
    pub scope: DiffScope,
    /// Ignore whitespace changes; `None` follows the settings.
    #[serde(default)]
    pub ignore_whitespace: Option<bool>,
}

/// Body of [`crate::routes::GIT_DIFF_FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffFileRequest {
    /// The repository.
    pub repo: RepoRef,
    /// What to compare.
    pub scope: DiffScope,
    /// Path of the file, relative to the repository root.
    pub path: String,
    /// Context lines, 0 to 20; `None` follows the settings.
    #[serde(default)]
    pub context: Option<u32>,
    /// Ignore whitespace changes; `None` follows the settings.
    #[serde(default)]
    pub ignore_whitespace: Option<bool>,
}

/// Body of [`crate::routes::GIT_BLOB`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBlobRequest {
    /// The repository.
    pub repo: RepoRef,
    /// The version of the file to read.
    pub rev: BlobRev,
    /// Path of the file, relative to the repository root.
    pub path: String,
}

/// Body of the path-list routes (stage, unstage, ignore). Between 1 and 500 paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitPathsRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Relative paths, 1 to 500 of them.
    pub paths: Vec<String>,
}

/// Body of the hunk routes (stage-hunks, unstage-hunks, discard-hunks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHunksRequest {
    /// The repository.
    pub repo: RepoRef,
    /// The diff the user saw.
    pub scope: DiffScope,
    /// Path of the file, relative to the repository root.
    pub path: String,
    /// `FileDiff.token` of the diff the user saw; a mismatch is `409 conflict`.
    pub token: String,
    /// Ids of the hunks to act on.
    pub hunks: Vec<u32>,
    /// Must be `true` for discard; the server refuses a discard without it.
    #[serde(default)]
    pub confirm: bool,
}

/// Body of [`crate::routes::GIT_DISCARD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiscardRequest {
    /// The repository.
    pub repo: RepoRef,
    /// Relative paths to discard, 1 to 500 of them.
    pub paths: Vec<String>,
    /// Must be `true` to discard; without it the response previews the files and performs nothing.
    #[serde(default)]
    pub confirm: bool,
    /// Also delete untracked files among `paths`.
    #[serde(default)]
    pub include_untracked: bool,
}

/// Response of [`crate::routes::GIT_DISCARD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiscardResponse {
    /// False when the request was a preview (no `confirm`).
    pub performed: bool,
    /// Tracked files that were or would be reverted.
    pub files: Vec<String>,
    /// Untracked files that were or would be deleted.
    pub untracked: Vec<String>,
    /// The status after the discard; `None` for a preview.
    pub status: Option<RepoStatus>,
}
