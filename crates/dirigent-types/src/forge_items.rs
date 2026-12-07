//! Wire types of forge items: issue and pull request summaries, check runs and merge outcomes. A summary carries what a
//! list shows; the full item is fetched from the forge when it is opened.

use serde::{Deserialize, Serialize};

/// State of an issue or pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// Open.
    Open,
    /// Closed without a merge.
    Closed,
    /// Merged (pull requests only).
    Merged,
}

/// One issue in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueSummary {
    /// Number of the issue within its repository.
    pub number: u64,
    /// Title.
    pub title: String,
    /// State of the issue.
    pub state: ItemState,
    /// Login name of the author.
    pub author: String,
    /// Time of the last update, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
    /// Web address of the issue.
    pub url: String,
    /// Label names of the issue: at most 50 labels of at most 100 characters each (enforced by the adapters).
    #[serde(default)]
    pub labels: Vec<String>,
}

/// One pull request in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullSummary {
    /// Number of the pull request within its repository.
    pub number: u64,
    /// Title.
    pub title: String,
    /// State of the pull request.
    pub state: ItemState,
    /// Login name of the author.
    pub author: String,
    /// Time of the last update, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
    /// Web address of the pull request.
    pub url: String,
    /// True for a draft pull request.
    pub draft: bool,
}

/// State of one check run of a pull request's head commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    /// Queued or running.
    Pending,
    /// Passed.
    Success,
    /// Failed.
    Failure,
    /// Finished without a verdict (for example a skipped check).
    Neutral,
    /// Cancelled before it finished.
    Cancelled,
}

/// One check run of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRun {
    /// Name of the check.
    pub name: String,
    /// State of the check.
    pub state: CheckState,
    /// Web address of the check's details, when the forge gives one.
    pub url: Option<String>,
}

/// How a pull request is merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    /// A merge commit.
    Merge,
    /// All commits squashed into one.
    Squash,
    /// Commits replayed on the base branch.
    Rebase,
}

/// Outcome of a merge request. `message` is safe to show and names the reason when `merged` is false.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeOutcome {
    /// True when the forge merged the pull request.
    pub merged: bool,
    /// Human-readable result or refusal reason.
    pub message: String,
}
