//! Gitea adapter (D6): URL shape and JSON mapping for Gitea. The JSON mapping is shared with the Forgejo adapter
//! through [`map`].
//!
//! The base URL is the instance root plus an optional sub-path (for example `https://gitea.example.org/gitea/`). The
//! API prefix `api/v1` is appended to it. Owner, repository and item values are pushed as single path segments, so a
//! `/`, `?`, `#` or `%` in user input is percent-encoded and cannot change the path. The names `.` and `..` are
//! refused outright.

pub mod map;

use reqwest::Method;
use serde_json::json;
use url::Url;

use crate::Forge;
use crate::client::{Endpoint, ForgeClient, read_body};
use crate::error::ForgeError;
use crate::model::{CheckRun, ForgeRef, IssueSummary, MergeMethod, MergeOutcome, Page, PullSummary};

/// Items per page, Gitea's maximum.
const PER_PAGE: &str = "100";

/// Largest comment text the adapters post, in bytes (the spec's comment limit). The JSON envelope is checked by the
/// client's own cap ([`crate::client::MAX_REQUEST_BODY_BYTES`]), which stays as the transport safety net.
const MAX_COMMENT_BYTES: usize = 65_536;
/// Gitea adapter over one configured forge client.
pub struct GiteaForge {
    client: ForgeClient,
}

impl GiteaForge {
    /// Wraps a client built for a Gitea forge.
    #[must_use]
    pub fn new(client: ForgeClient) -> Self {
        Self { client }
    }

    /// Builds `<base>/api/v1/repos/{owner}/{repo}/<rest...>`. Each name and segment is pushed as one
    /// percent-encoded segment.
    fn repo_url(&self, owner: &str, repo: &str, rest: &[&str]) -> Result<Url, ForgeError> {
        let mut url = self.client.base_url().clone();
        url.set_query(None);
        {
            let mut parts =
                url.path_segments_mut().map_err(|()| ForgeError::Malformed { field: "base_url" })?;
            parts
                .pop_if_empty()
                .push("api")
                .push("v1")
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

    /// Reads a list endpoint page by page with `page` and `per_page`. The walk stops at the first empty page. When
    /// the configured page limit is reached after a non-empty page, the result is `truncated`, because more pages
    /// may exist.
    async fn list<T>(
        &self,
        endpoint: Endpoint,
        owner: &str,
        repo: &str,
        rest: &[&str],
        parse: fn(&[u8]) -> Result<Vec<T>, ForgeError>,
    ) -> Result<Page<T>, ForgeError> {
        let max_pages = self.client.max_pages();
        let mut items = Vec::new();
        let mut page: u32 = 1;
        loop {
            let url = paged(self.repo_url(owner, repo, rest)?, page);
            let batch = parse(&self.get_body(endpoint, url).await?)?;
            if batch.is_empty() {
                return Ok(Page { items, truncated: false });
            }
            items.extend(batch);
            if page >= max_pages {
                return Ok(Page { items, truncated: true });
            }
            page += 1;
        }
    }
}

/// Rejects the names that would address the parent of the repository path. Every other name is encoded as one segment.
fn checked_name<'a>(name: &'a str, field: &'static str) -> Result<&'a str, ForgeError> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(ForgeError::Malformed { field });
    }
    Ok(name)
}

/// Adds the page number and the page size to a list URL.
fn paged(mut url: Url, page: u32) -> Url {
    url.query_pairs_mut().append_pair("per_page", PER_PAGE).append_pair("page", &page.to_string());
    url
}

impl Forge for GiteaForge {
    async fn list_issues(&self, owner: &str, repo: &str) -> Result<Page<IssueSummary>, ForgeError> {
        self.list(Endpoint::ListIssues, owner, repo, &["issues"], map::issues).await
    }

    async fn list_pulls(&self, owner: &str, repo: &str) -> Result<Page<PullSummary>, ForgeError> {
        self.list(Endpoint::ListPulls, owner, repo, &["pulls"], map::pulls).await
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
        let page = self
            .list(
                Endpoint::ListChecks,
                &item.owner,
                &item.repo,
                &["commits", sha.as_str(), "statuses"],
                map::checks,
            )
            .await?;
        Ok(page.items)
    }

    async fn merge_pull(&self, item: &ForgeRef, method: MergeMethod) -> Result<MergeOutcome, ForgeError> {
        let number = item.number.to_string();
        let url = self.repo_url(&item.owner, &item.repo, &["pulls", number.as_str(), "merge"])?;
        let payload = json!({ "Do": map::merge_method(method) });
        let response =
            match self.client.send_json(Method::POST, Endpoint::MergePull, url, Some(payload)).await {
                Ok(response) => response,
                // Gitea answers 405 when the pull request cannot be merged (conflicts, unmet required checks).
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
