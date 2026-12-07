//! GitLab adapter (D6): URL shape and JSON mapping for merge requests and pipelines.
//!
//! The project is addressed by its full path as one percent-encoded segment (`owner%2Frepo`). The adapter builds
//! that segment itself; a `/` in the owner or repository name is encoded once, never twice. The base URL carries the
//! API prefix (for example `https://gitlab.example.com/api/v4/`).

mod map;

use reqwest::Method;
use serde_json::Value;
use url::Url;

use crate::Forge;
use crate::client::{Endpoint, ForgeClient, read_body};
use crate::conditional::{Conditional, Polled, Validators};
use crate::error::ForgeError;
use crate::model::{
    CheckRun, ForgeItemKind, ForgeRef, IssueSummary, MergeMethod, MergeOutcome, Page, PullSummary,
};
use crate::paging::{collect, next_from_x_next_page};

/// Items per page, GitLab's maximum.
const PER_PAGE: &str = "100";

/// Largest comment text the adapters post, in bytes (the spec's comment limit). The JSON envelope is checked by the
/// client's own cap ([`crate::client::MAX_REQUEST_BODY_BYTES`]), which stays as the transport safety net.
const MAX_COMMENT_BYTES: usize = 65_536;
/// GitLab adapter over one configured forge client.
pub struct GitlabForge {
    client: ForgeClient,
}

impl GitlabForge {
    /// Wraps a client built for a GitLab forge.
    #[must_use]
    pub fn new(client: ForgeClient) -> Self {
        Self { client }
    }

    /// Builds `<base>/projects/{owner}%2F{repo}/<rest...>`. The project path is one segment; each `rest` entry is one
    /// segment too.
    fn project_url(&self, owner: &str, repo: &str, rest: &[&str]) -> Result<Url, ForgeError> {
        let project = format!("{}/{}", checked_name(owner, "owner")?, checked_name(repo, "repo")?);
        let mut url = self.client.base_url().clone();
        url.set_query(None);
        {
            let mut parts =
                url.path_segments_mut().map_err(|()| ForgeError::Malformed { field: "base_url" })?;
            parts.pop_if_empty().push("projects").push(&project);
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

/// Rejects the names that would address the parent of the project path. Every other name is encoded as one segment.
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

impl GitlabForge {
    /// Polls the first page of the issues of a project with the stored validators (PI12). GitLab sends `Last-Modified`,
    /// which is stored and sent back as `If-Modified-Since`. A `304` is [`Polled::NotModified`].
    ///
    /// # Errors
    /// As [`ForgeClient::send_conditional`], plus [`ForgeError::Malformed`] for a bad name or body.
    pub async fn poll_issues(
        &self,
        owner: &str,
        repo: &str,
        validators: Option<&Validators>,
    ) -> Result<Polled<IssueSummary>, ForgeError> {
        let url = with_per_page(self.project_url(owner, repo, &["issues"])?);
        match self.client.send_conditional(Endpoint::ListIssues, url, validators).await? {
            Conditional::NotModified => Ok(Polled::NotModified),
            Conditional::Fresh { body, validators } => {
                Ok(Polled::Fresh { items: map::issues(&body)?, validators })
            }
        }
    }

    /// Polls the first page of the merge requests of a project with the stored validators (PI12).
    ///
    /// # Errors
    /// As [`GitlabForge::poll_issues`].
    pub async fn poll_pulls(
        &self,
        owner: &str,
        repo: &str,
        validators: Option<&Validators>,
    ) -> Result<Polled<PullSummary>, ForgeError> {
        let url = with_per_page(self.project_url(owner, repo, &["merge_requests"])?);
        match self.client.send_conditional(Endpoint::ListPulls, url, validators).await? {
            Conditional::NotModified => Ok(Polled::NotModified),
            Conditional::Fresh { body, validators } => {
                Ok(Polled::Fresh { items: map::merge_requests(&body)?, validators })
            }
        }
    }
}

impl Forge for GitlabForge {
    async fn list_issues(&self, owner: &str, repo: &str) -> Result<Page<IssueSummary>, ForgeError> {
        let first = with_per_page(self.project_url(owner, repo, &["issues"])?);
        collect(
            &self.client,
            Endpoint::ListIssues,
            first,
            self.client.max_pages(),
            false,
            next_from_x_next_page,
            map::issues,
        )
        .await
    }

    async fn list_pulls(&self, owner: &str, repo: &str) -> Result<Page<PullSummary>, ForgeError> {
        let first = with_per_page(self.project_url(owner, repo, &["merge_requests"])?);
        collect(
            &self.client,
            Endpoint::ListPulls,
            first,
            self.client.max_pages(),
            false,
            next_from_x_next_page,
            map::merge_requests,
        )
        .await
    }

    async fn get_issue(&self, item: &ForgeRef) -> Result<IssueSummary, ForgeError> {
        let number = item.number.to_string();
        let url = self.project_url(&item.owner, &item.repo, &["issues", number.as_str()])?;
        map::issue(&self.get_body(Endpoint::GetIssue, url).await?)
    }

    async fn get_pull(&self, item: &ForgeRef) -> Result<PullSummary, ForgeError> {
        let number = item.number.to_string();
        let url = self.project_url(&item.owner, &item.repo, &["merge_requests", number.as_str()])?;
        map::merge_request(&self.get_body(Endpoint::GetPull, url).await?)
    }

    async fn list_checks(&self, item: &ForgeRef) -> Result<Vec<CheckRun>, ForgeError> {
        let number = item.number.to_string();
        let mr_url = self.project_url(&item.owner, &item.repo, &["merge_requests", number.as_str()])?;
        let sha = map::head_sha(&self.get_body(Endpoint::GetPull, mr_url).await?)?;

        // The newest pipeline of the head commit; a commit without a pipeline has no checks.
        let mut pipelines_url = self.project_url(&item.owner, &item.repo, &["pipelines"])?;
        pipelines_url.query_pairs_mut().append_pair("sha", &sha);
        let pipeline = map::first_pipeline_id(&self.get_body(Endpoint::ListChecks, pipelines_url).await?)?;
        let Some(pipeline_id) = pipeline else {
            return Ok(Vec::new());
        };

        let pid = pipeline_id.to_string();
        let jobs_url =
            with_per_page(self.project_url(&item.owner, &item.repo, &["pipelines", pid.as_str(), "jobs"])?);
        let page = collect(
            &self.client,
            Endpoint::ListChecks,
            jobs_url,
            self.client.max_pages(),
            false,
            next_from_x_next_page,
            map::checks,
        )
        .await?;
        Ok(page.items)
    }

    async fn merge_pull(&self, item: &ForgeRef, method: MergeMethod) -> Result<MergeOutcome, ForgeError> {
        let number = item.number.to_string();
        let url = self.project_url(&item.owner, &item.repo, &["merge_requests", number.as_str(), "merge"])?;
        let payload: Value = map::merge_payload(method);
        let response = match self.client.send_json(Method::PUT, Endpoint::MergePull, url, Some(payload)).await
        {
            Ok(response) => response,
            // GitLab answers 405 when the merge request cannot be merged (conflicts, pending required checks).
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
        let collection = match item.kind {
            ForgeItemKind::Issue => "issues",
            ForgeItemKind::Pull => "merge_requests",
        };
        let url = self.project_url(&item.owner, &item.repo, &[collection, number.as_str(), "notes"])?;
        let response = self
            .client
            .send_json(Method::POST, Endpoint::CreateComment, url, Some(serde_json::json!({ "body": body })))
            .await?;
        let _ = read_body(response).await?;
        Ok(())
    }
}
