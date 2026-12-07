//! Forgejo adapter (D6): URL shape and JSON mapping for Forgejo. Forgejo is a Gitea fork with the same v1 API, so the
//! request logic is the Gitea adapter's and the mapping is re-exported through [`map`]. Only the type name and the
//! forge kind differ here, so a later divergence can be made in this module alone.

pub mod map;

use crate::Forge;
use crate::client::ForgeClient;
use crate::error::ForgeError;
use crate::gitea::GiteaForge;
use crate::model::{CheckRun, ForgeRef, IssueSummary, MergeMethod, MergeOutcome, Page, PullSummary};

/// Largest comment text the adapters post, in bytes (the spec's comment limit). The JSON envelope is checked by the
/// client's own cap ([`crate::client::MAX_REQUEST_BODY_BYTES`]), which stays as the transport safety net.
const MAX_COMMENT_BYTES: usize = 65_536;
/// Forgejo adapter over one configured forge client.
pub struct ForgejoForge {
    inner: GiteaForge,
}

impl ForgejoForge {
    /// Wraps a client built for a Forgejo forge.
    #[must_use]
    pub fn new(client: ForgeClient) -> Self {
        Self { inner: GiteaForge::new(client) }
    }
}

impl Forge for ForgejoForge {
    async fn list_issues(&self, owner: &str, repo: &str) -> Result<Page<IssueSummary>, ForgeError> {
        self.inner.list_issues(owner, repo).await
    }

    async fn list_pulls(&self, owner: &str, repo: &str) -> Result<Page<PullSummary>, ForgeError> {
        self.inner.list_pulls(owner, repo).await
    }

    async fn get_issue(&self, item: &ForgeRef) -> Result<IssueSummary, ForgeError> {
        self.inner.get_issue(item).await
    }

    async fn get_pull(&self, item: &ForgeRef) -> Result<PullSummary, ForgeError> {
        self.inner.get_pull(item).await
    }

    async fn list_checks(&self, item: &ForgeRef) -> Result<Vec<CheckRun>, ForgeError> {
        self.inner.list_checks(item).await
    }

    async fn merge_pull(&self, item: &ForgeRef, method: MergeMethod) -> Result<MergeOutcome, ForgeError> {
        self.inner.merge_pull(item, method).await
    }

    async fn create_comment(&self, item: &ForgeRef, body: &str) -> Result<(), ForgeError> {
        if body.len() > MAX_COMMENT_BYTES {
            return Err(ForgeError::Malformed { field: "body" });
        }
        self.inner.create_comment(item, body).await
    }
}
