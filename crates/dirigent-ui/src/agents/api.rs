//! Catalog requests made by the agents page. Each call is a thin wrapper over the shared `post` helper, using the
//! route constants and bodies from `dirigent-protocol`. The server routes (CAT-14) are not merged yet, so this module
//! is written against the contract shapes only.

use dirigent_protocol::api::{
    AddAgentRequest, AgentRef, AuthenticateRequest, CatalogResponse, InstallRequest, JobRef,
    LoginInputRequest, LoginRef, LoginStartRequest, PinRequest, RegistryListResponse, UninstallRequest,
    UpdateAgentRequest, UpdatesRequest, UpdatesResponse, ValidateResponse,
};
use dirigent_protocol::routes::{
    AGENTS_ADD, AGENTS_INSTALL, AGENTS_PIN, AGENTS_UNINSTALL, AGENTS_UPDATE, AGENTS_UPDATES, AGENTS_VALIDATE,
    AUTH_AUTHENTICATE, AUTH_INFO, CATALOG_LIST, CATALOG_REFRESH, CATALOG_REGISTRY, LOGIN_CANCEL, LOGIN_INPUT,
    LOGIN_START,
};
use dirigent_types::{AgentId, AuthInfo, CatalogEntry, RegistryInfo};

use crate::api::{CommandError, post};

/// Validates a pasted or typed agent (`agents/validate`). Errors and lints come back in the response, not as an
/// `Err`, so the dialog can show them inline.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn validate(csrf: &str, request: &AddAgentRequest) -> Result<ValidateResponse, CommandError> {
    post(AGENTS_VALIDATE, Some(csrf), request).await
}

/// Adds an agent to the catalog (`agents/add`) and returns its entry.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn add(csrf: &str, request: &AddAgentRequest) -> Result<CatalogEntry, CommandError> {
    post(AGENTS_ADD, Some(csrf), request).await
}

/// Lists the ACP registry agents with their install options (`catalog/registry`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn registry(csrf: &str) -> Result<RegistryListResponse, CommandError> {
    post(CATALOG_REGISTRY, Some(csrf), &serde_json::json!({})).await
}

/// Changes an agent's overrides (`agents/update`). Secret values travel in `secrets` only and are never returned.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn update_agent(csrf: &str, request: &UpdateAgentRequest) -> Result<CatalogEntry, CommandError> {
    post(AGENTS_UPDATE, Some(csrf), request).await
}

/// Reads the sign-in state and options of an agent (`auth/info`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn auth_info(csrf: &str, agent_id: AgentId) -> Result<AuthInfo, CommandError> {
    post(AUTH_INFO, Some(csrf), &AgentRef { agent_id }).await
}

/// Signs in through an announced ACP method (`auth/authenticate`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn authenticate(csrf: &str, request: &AuthenticateRequest) -> Result<AuthInfo, CommandError> {
    post(AUTH_AUTHENTICATE, Some(csrf), request).await
}

/// Starts a terminal sign-in (`logins/start`) and returns the login to follow on the socket.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn login_start(csrf: &str, request: &LoginStartRequest) -> Result<LoginRef, CommandError> {
    post(LOGIN_START, Some(csrf), request).await
}

/// Sends one line to a running terminal sign-in (`logins/input`). The text is never logged or stored by the UI.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn login_input(csrf: &str, request: &LoginInputRequest) -> Result<(), CommandError> {
    crate::api::post_empty(LOGIN_INPUT, Some(csrf), request).await
}

/// Cancels a running terminal sign-in (`logins/cancel`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn login_cancel(csrf: &str, login: &LoginRef) -> Result<(), CommandError> {
    crate::api::post_empty(LOGIN_CANCEL, Some(csrf), login).await
}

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
