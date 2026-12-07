//! Forge clients for Dirigent (P4): read issues, pull requests and checks from GitHub, GitLab, Gitea and Forgejo,
//! and perform the explicit user actions (merge, comment). Polling only; no inbound webhooks (decision D2).
//!
//! This crate holds the shared shell: the error type, the token type that never prints its value, the model
//! re-exports and the [`Forge`] trait. The adapters and the URL, rate and paging rules are filled in by later tasks.

#![forbid(unsafe_code)]

pub mod base_url;
pub mod bucket;
pub mod client;
pub mod clock;
pub mod conditional;
pub mod error;
pub mod forgejo;
pub mod gitea;
pub mod github;
pub mod gitlab;
pub mod model;
pub mod paging;
pub mod token;

// The HTTP client and the URL parser are used by the adapters of PI2 on; they are linked now so the dependency
// graph is fixed in this task.
use reqwest as _;
use tokio as _;
use url as _;

pub use dirigent_types::ForgeKind;
pub use error::ForgeError;
pub use model::Page;
pub use token::ForgeToken;

use dirigent_types::{CheckRun, ForgeRef, IssueSummary, MergeMethod, MergeOutcome, PullSummary};

/// Common interface of the four forge adapters (decision D6).
///
/// Reads are polled. Writes ([`Forge::merge_pull`], [`Forge::create_comment`]) run only on an explicit user action.
/// The owner and repository arguments are checked by the adapter before they enter a URL.
// Adapters are used through generics, not `dyn`, so the futures need not be `Send` in the trait itself.
#[allow(async_fn_in_trait)]
pub trait Forge {
    /// Lists issues of a repository, following at most the configured number of pages.
    async fn list_issues(&self, owner: &str, repo: &str) -> Result<Page<IssueSummary>, ForgeError>;

    /// Lists pull requests (merge requests on GitLab) of a repository.
    async fn list_pulls(&self, owner: &str, repo: &str) -> Result<Page<PullSummary>, ForgeError>;

    /// Fetches one issue by its number.
    async fn get_issue(&self, item: &ForgeRef) -> Result<IssueSummary, ForgeError>;

    /// Fetches one pull request by its number.
    async fn get_pull(&self, item: &ForgeRef) -> Result<PullSummary, ForgeError>;

    /// Lists the check runs of the head commit of a pull request.
    async fn list_checks(&self, item: &ForgeRef) -> Result<Vec<CheckRun>, ForgeError>;

    /// Merges a pull request with the given method. Only on an explicit user action.
    async fn merge_pull(&self, item: &ForgeRef, method: MergeMethod) -> Result<MergeOutcome, ForgeError>;

    /// Posts a comment on an issue or pull request. Only on an explicit user action.
    async fn create_comment(&self, item: &ForgeRef, body: &str) -> Result<(), ForgeError>;
}
