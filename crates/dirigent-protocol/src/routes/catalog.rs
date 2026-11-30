//! Routes of the agent catalog: entries, installs, sign-in, jobs and the sandbox (P1-A4).

/// The catalog with status and jobs. Body: empty object. Response: [`crate::api::CatalogResponse`].
pub const CATALOG_LIST: &str = "/api/v1/catalog/list";
/// Refresh the registry snapshot; offline answers `Ok` with `offline: true`. Body: empty object. Response:
/// [`dirigent_types::RegistryInfo`].
pub const CATALOG_REFRESH: &str = "/api/v1/catalog/refresh";
/// The registry's agents for the add dialog. Body: empty object. Response: [`crate::api::RegistryListResponse`].
pub const CATALOG_REGISTRY: &str = "/api/v1/catalog/registry";
/// Check an agent to add without saving it. Body: [`crate::api::AddAgentRequest`]. Response:
/// [`crate::api::ValidateResponse`].
pub const AGENTS_VALIDATE: &str = "/api/v1/agents/validate";
/// Add an agent. Body: [`crate::api::AddAgentRequest`]. Response: [`dirigent_types::CatalogEntry`].
pub const AGENTS_ADD: &str = "/api/v1/agents/add";
/// Change an agent's overrides. Body: [`crate::api::UpdateAgentRequest`]. Response:
/// [`dirigent_types::CatalogEntry`].
pub const AGENTS_UPDATE: &str = "/api/v1/agents/update";
/// Remove an added agent; built-ins are only disabled. Body: [`crate::api::AgentRef`]. Response:
/// [`crate::api::Ack`].
pub const AGENTS_REMOVE: &str = "/api/v1/agents/remove";
/// Install an agent. Body: [`crate::api::InstallRequest`]. Response: [`crate::api::JobRef`].
pub const AGENTS_INSTALL: &str = "/api/v1/agents/install";
/// Uninstall a version. Body: [`crate::api::UninstallRequest`]. Response: [`crate::api::JobRef`].
pub const AGENTS_UNINSTALL: &str = "/api/v1/agents/uninstall";
/// Pin a version. Body: [`crate::api::PinRequest`]. Response: [`dirigent_types::CatalogEntry`].
pub const AGENTS_PIN: &str = "/api/v1/agents/pin";
/// Look for updates. Body: [`crate::api::UpdatesRequest`]. Response: [`crate::api::UpdatesResponse`].
pub const AGENTS_UPDATES: &str = "/api/v1/agents/updates";
/// Run a health check. Body: [`crate::api::PreflightRequest`]. Response: [`dirigent_types::AgentStatus`].
pub const AGENTS_PREFLIGHT: &str = "/api/v1/agents/preflight";
/// Controls of an agent before any session exists (a probe session). Body: [`crate::api::AgentRef`].
/// Response: [`dirigent_types::SessionControls`].
pub const AGENTS_CONTROLS: &str = "/api/v1/agents/controls";
/// Sign-in state and options. Body: [`crate::api::AgentRef`]. Response: [`dirigent_types::AuthInfo`].
pub const AUTH_INFO: &str = "/api/v1/agents/auth/info";
/// Sign in with an announced method. Body: [`crate::api::AuthenticateRequest`]. Response:
/// [`dirigent_types::AuthInfo`].
pub const AUTH_AUTHENTICATE: &str = "/api/v1/agents/auth/authenticate";
/// Sign out. Body: [`crate::api::AgentRef`]. Response: [`dirigent_types::AuthInfo`].
pub const AUTH_LOGOUT: &str = "/api/v1/agents/auth/logout";
/// Start a terminal sign-in. Body: [`crate::api::LoginStartRequest`]. Response: [`crate::api::LoginRef`].
pub const LOGIN_START: &str = "/api/v1/logins/start";
/// Type a line into a terminal sign-in; never logged or stored. Body: [`crate::api::LoginInputRequest`].
/// Response: [`crate::api::Ack`].
pub const LOGIN_INPUT: &str = "/api/v1/logins/input";
/// Cancel a terminal sign-in. Body: [`crate::api::LoginRef`]. Response: [`crate::api::Ack`].
pub const LOGIN_CANCEL: &str = "/api/v1/logins/cancel";
/// State and recent output of a terminal sign-in. Body: [`crate::api::LoginRef`]. Response:
/// [`crate::api::LoginStatus`].
pub const LOGIN_STATUS: &str = "/api/v1/logins/status";
/// Install jobs. Body: empty object. Response: [`crate::api::JobsResponse`].
pub const JOBS_LIST: &str = "/api/v1/jobs/list";
/// Cancel a job. Body: [`crate::api::JobRef`]. Response: [`crate::api::Ack`].
pub const JOBS_CANCEL: &str = "/api/v1/jobs/cancel";
/// Sandbox endpoint and containers. Body: empty object. Response: [`crate::api::SandboxStatus`].
pub const SANDBOX_STATUS: &str = "/api/v1/sandbox/status";
/// Prove the endpoint sees Dirigent's paths (a mount round trip). Body: empty object. Response:
/// [`crate::api::SandboxStatus`].
pub const SANDBOX_CHECK: &str = "/api/v1/sandbox/check";
/// Stop a workspace's container. Body: [`crate::api::WorkspaceRef`]. Response: [`crate::api::Ack`].
pub const SANDBOX_STOP: &str = "/api/v1/sandbox/stop";
