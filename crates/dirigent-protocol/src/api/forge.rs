//! Request and response bodies of the forge routes (`routes/forge.rs`). Every body derives `Debug, Clone, PartialEq, Eq,
//! Serialize, Deserialize`, except the token body, whose `Debug` is written by hand so a token never reaches a log.

use dirigent_types::{
    CheckRun, ForgeConfig, ForgeId, ForgeRef, IssueSummary, MergeMethod, ProjectId, PullSummary, TaskId,
};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::FORGE_ADD`]: the configuration to add, or to replace when its `id` exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeAddRequest {
    /// The configuration. It has no token field; tokens go through [`ForgeTokenSetRequest`].
    pub forge: ForgeConfig,
}

/// Response of [`crate::routes::FORGE_LIST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeListResponse {
    /// Configured forges.
    pub forges: Vec<ForgeConfig>,
}

/// Body of [`crate::routes::FORGE_REMOVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeRemoveRequest {
    /// The forge to remove, together with its stored token.
    pub id: ForgeId,
}

/// Body of [`crate::routes::FORGE_TOKEN_SET`]. The token is write-only: the server stores it in the secret scope and
/// answers with [`ForgeTokenResponse`]. The `Debug` output hides the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeTokenSetRequest {
    /// The forge the token belongs to.
    pub id: ForgeId,
    /// The token; an empty string removes the stored token.
    pub token: String,
}

impl std::fmt::Debug for ForgeTokenSetRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForgeTokenSetRequest").field("id", &self.id).field("token", &"<redacted>").finish()
    }
}

/// Response of [`crate::routes::FORGE_TOKEN_SET`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeTokenResponse {
    /// True when a token is stored after the call.
    pub has_token: bool,
}

/// Body of [`crate::routes::FORGE_ISSUES`] and [`crate::routes::FORGE_PULLS`]: one repository of a forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeRepoRequest {
    /// The configured forge.
    pub forge: ForgeId,
    /// Owner of the repository.
    pub owner: String,
    /// Name of the repository.
    pub repo: String,
}

/// Response of [`crate::routes::FORGE_ISSUES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeIssuesResponse {
    /// Issues, newest update first.
    pub issues: Vec<IssueSummary>,
    /// True when the page cap cut the list.
    pub truncated: bool,
}

/// Response of [`crate::routes::FORGE_PULLS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgePullsResponse {
    /// Pull requests, newest update first.
    pub pulls: Vec<PullSummary>,
    /// True when the page cap cut the list.
    pub truncated: bool,
}

/// Body of [`crate::routes::FORGE_CHECKS`]: one pull request; `item.kind` must be `pull`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeChecksRequest {
    /// The pull request.
    pub item: ForgeRef,
}

/// Response of [`crate::routes::FORGE_CHECKS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeChecksResponse {
    /// Check runs of the pull request's head commit.
    pub checks: Vec<CheckRun>,
}

/// Body of [`crate::routes::FORGE_MERGE`]: merges one pull request. The response is `dirigent_types::MergeOutcome`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeMergeRequest {
    /// The pull request; `item.kind` must be `pull`.
    pub item: ForgeRef,
    /// How to merge it.
    pub method: MergeMethod,
}

/// Body of [`crate::routes::FORGE_TO_TASK`]: makes a task of an issue or pull request in a project. Response:
/// [`ForgeToTaskResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeToTaskRequest {
    /// The item to turn into a task.
    pub item: ForgeRef,
    /// The project the task belongs to.
    pub project_id: ProjectId,
}

/// Response of [`crate::routes::FORGE_TO_TASK`]: the task made of the item. It is the existing task when the item already
/// has one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeToTaskResponse {
    /// Identifier of the task.
    pub task_id: TaskId,
}
