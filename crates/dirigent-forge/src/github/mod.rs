//! GitHub adapter (D6): URL shape and JSON mapping for GitHub.com and GitHub Enterprise.
//!
//! Every URL is the validated base URL plus path segments. Owner, repository and item values are pushed as single
//! path segments, so a `/`, `?`, `#` or `%` in user input is percent-encoded and cannot change the path. The names
//! `.` and `..` are refused outright.

mod map;

use reqwest::Method;
use serde_json::json;
use url::Url;

use crate::Forge;
use crate::client::{Endpoint, ForgeClient, read_body};
use crate::conditional::{Conditional, Polled, Validators};
use crate::error::ForgeError;
use crate::model::{CheckRun, ForgeRef, IssueSummary, MergeMethod, MergeOutcome, Page, PullSummary};
use crate::paging::{collect, next_from_link_header};

/// Items per page, GitHub's maximum.
const PER_PAGE: &str = "100";

/// Largest comment text the adapters post, in bytes (the spec's comment limit). The JSON envelope is checked by the
/// client's own cap ([`crate::client::MAX_REQUEST_BODY_BYTES`]), which stays as the transport safety net.
const MAX_COMMENT_BYTES: usize = 65_536;
/// GitHub adapter over one configured forge client.
pub struct GithubForge {
    client: ForgeClient,
}

impl GithubForge {
    /// Wraps a client built for a GitHub forge.
    #[must_use]
    pub fn new(client: ForgeClient) -> Self {
        Self { client }
    }

    /// Builds `<base>/repos/{owner}/{repo}/<rest...>`. Each name and segment is pushed as one percent-encoded segment.
    fn repo_url(&self, owner: &str, repo: &str, rest: &[&str]) -> Result<Url, ForgeError> {
        let mut url = self.client.base_url().clone();
        url.set_query(None);
        {
            let mut parts =
                url.path_segments_mut().map_err(|()| ForgeError::Malformed { field: "base_url" })?;
            parts
                .pop_if_empty()
                .push("repos")
                .push(checked_name(owner, "owner")?)
                .push(checked_name(repo, "repo")?);
            for segment in rest {
                parts.push(segment);
            }
        }
        Ok(url)
    }

    /// Sends a GET and returns the whole body.
    async fn get_body(&self, endpoint: Endpoint, url: Url) -> Result<Vec<u8>, ForgeError> {
        let response = self.client.send(Method::GET, endpoint, url).await?;
        read_body(response).await
    }
}

/// Rejects the names that would address the parent of the repository path. Every other name is encoded as one segment.
fn checked_name<'a>(name: &'a str, field: &'static str) -> Result<&'a str, ForgeError> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(ForgeError::Malformed { field });
    }
    Ok(name)
}

/// Adds the page size to a list URL.
fn with_per_page(mut url: Url) -> Url {
    url.query_pairs_mut().append_pair("per_page", PER_PAGE);
    url
}

impl GithubForge {
    /// Polls the first page of the issues of a repository with the stored validators (PI12). A `304` is
    /// [`Polled::NotModified`]. Only the first page is polled; the full list is read by [`Forge::list_issues`].
    ///
    /// # Errors
    /// As [`ForgeClient::send_conditional`], plus [`ForgeError::Malformed`] for a bad name or body.
    pub async fn poll_issues(
        &self,
        owner: &str,
        repo: &str,
        validators: Option<&Validators>,
    ) -> Result<Polled<IssueSummary>, ForgeError> {
        let url = with_per_page(self.repo_url(owner, repo, &["issues"])?);
        match self.client.send_conditional(Endpoint::ListIssues, url, validators).await? {
            Conditional::NotModified => Ok(Polled::NotModified),
            Conditional::Fresh { body, validators } => {
                Ok(Polled::Fresh { items: map::issues(&body)?, validators })
            }
        }
    }

    /// Polls the first page of the pull requests of a repository with the stored validators (PI12).
    ///
    /// # Errors
    /// As [`GithubForge::poll_issues`].
    pub async fn poll_pulls(
        &self,
        owner: &str,
        repo: &str,
        validators: Option<&Validators>,
    ) -> Result<Polled<PullSummary>, ForgeError> {
        let url = with_per_page(self.repo_url(owner, repo, &["pulls"])?);
        match self.client.send_conditional(Endpoint::ListPulls, url, validators).await? {
            Conditional::NotModified => Ok(Polled::NotModified),
            Conditional::Fresh { body, validators } => {
                Ok(Polled::Fresh { items: map::pulls(&body)?, validators })
            }
        }
    }
}

impl Forge for GithubForge {
    async fn list_issues(&self, owner: &str, repo: &str) -> Result<Page<IssueSummary>, ForgeError> {
        let first = with_per_page(self.repo_url(owner, repo, &["issues"])?);
        collect(
            &self.client,
            Endpoint::ListIssues,
            first,
            self.client.max_pages(),
            false,
            next_from_link_header,
            map::issues,
        )
        .await
    }

    async fn list_pulls(&self, owner: &str, repo: &str) -> Result<Page<PullSummary>, ForgeError> {
        let first = with_per_page(self.repo_url(owner, repo, &["pulls"])?);
        collect(
            &self.client,
            Endpoint::ListPulls,
            first,
            self.client.max_pages(),
            false,
            next_from_link_header,
            map::pulls,
        )
        .await
    }

    async fn get_issue(&self, item: &ForgeRef) -> Result<IssueSummary, ForgeError> {
        let number = item.number.to_string();
        let url = self.repo_url(&item.owner, &item.repo, &["issues", number.as_str()])?;
        map::issue(&self.get_body(Endpoint::GetIssue, url).await?)
    }

    async fn get_pull(&self, item: &ForgeRef) -> Result<PullSummary, ForgeError> {
        let number = item.number.to_string();
        let url = self.repo_url(&item.owner, &item.repo, &["pulls", number.as_str()])?;
        map::pull(&self.get_body(Endpoint::GetPull, url).await?)
    }

    async fn list_checks(&self, item: &ForgeRef) -> Result<Vec<CheckRun>, ForgeError> {
        let number = item.number.to_string();
        let pull_url = self.repo_url(&item.owner, &item.repo, &["pulls", number.as_str()])?;
        let sha = map::head_sha(&self.get_body(Endpoint::GetPull, pull_url).await?)?;
        let url = with_per_page(self.repo_url(
            &item.owner,
            &item.repo,
            &["commits", sha.as_str(), "check-runs"],
        )?);
        map::checks(&self.get_body(Endpoint::ListChecks, url).await?)
    }

    async fn merge_pull(&self, item: &ForgeRef, method: MergeMethod) -> Result<MergeOutcome, ForgeError> {
        let number = item.number.to_string();
        let url = self.repo_url(&item.owner, &item.repo, &["pulls", number.as_str(), "merge"])?;
        let payload = json!({ "merge_method": map::merge_method(method) });
        let response = match self.client.send_json(Method::PUT, Endpoint::MergePull, url, Some(payload)).await
        {
            Ok(response) => response,
            // GitHub answers 405 when the pull request cannot be merged (conflicts, unmet required checks).
            Err(ForgeError::Unexpected { status: 405 }) => return Err(ForgeError::Conflict),
            Err(error) => return Err(error),
        };
        map::merge(&read_body(response).await?)
    }

    async fn create_comment(&self, item: &ForgeRef, body: &str) -> Result<(), ForgeError> {
        if body.len() > MAX_COMMENT_BYTES {
            return Err(ForgeError::Malformed { field: "body" });
        }
        let number = item.number.to_string();
        let url = self.repo_url(&item.owner, &item.repo, &["issues", number.as_str(), "comments"])?;
        let response = self
            .client
            .send_json(Method::POST, Endpoint::CreateComment, url, Some(json!({ "body": body })))
            .await?;
        let _ = read_body(response).await?;
        Ok(())
    }
}
