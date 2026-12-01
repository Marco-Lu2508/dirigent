//! Catalog requests made by the agents page. Each call is a thin wrapper over the shared `post` helper, using the
//! route constants and bodies from `dirigent-protocol`. The server routes (CAT-14) are not merged yet, so this module
//! is written against the contract shapes only.

use dirigent_protocol::api::{
    CatalogResponse, InstallRequest, JobRef, PinRequest, UninstallRequest, UpdatesRequest, UpdatesResponse,
};
use dirigent_protocol::routes::{
    AGENTS_INSTALL, AGENTS_PIN, AGENTS_UNINSTALL, AGENTS_UPDATES, CATALOG_LIST, CATALOG_REFRESH,
};
use dirigent_types::{AgentId, CatalogEntry, RegistryInfo};

use crate::api::{CommandError, post};

/// Fetches the catalog, its registry snapshot and its jobs (`catalog/list`). The body is an empty object.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn list(csrf: &str) -> Result<CatalogResponse, CommandError> {
    post(CATALOG_LIST, Some(csrf), &serde_json::json!({})).await
}

/// Asks the server to refresh the registry snapshot. An offline registry answers `Ok` with `offline: true`.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn refresh(csrf: &str) -> Result<RegistryInfo, CommandError> {
    post(CATALOG_REFRESH, Some(csrf), &serde_json::json!({})).await
}

/// Starts an install job. `confirm` is the echoed text when the entry asks for one.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn install(csrf: &str, request: &InstallRequest) -> Result<JobRef, CommandError> {
    post(AGENTS_INSTALL, Some(csrf), request).await
}

/// Starts an uninstall job.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn uninstall(csrf: &str, request: &UninstallRequest) -> Result<JobRef, CommandError> {
    post(AGENTS_UNINSTALL, Some(csrf), request).await
}

/// Pins or holds a version and returns the refreshed entry.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn pin(csrf: &str, request: &PinRequest) -> Result<CatalogEntry, CommandError> {
    post(AGENTS_PIN, Some(csrf), request).await
}

/// Looks for updates of one agent, or of all of them when `agent_id` is `None`.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn updates(csrf: &str, agent_id: Option<AgentId>) -> Result<UpdatesResponse, CommandError> {
    post(AGENTS_UPDATES, Some(csrf), &UpdatesRequest { agent_id }).await
}
