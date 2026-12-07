//! Bodies of the agent catalog routes (install, sign-in, jobs, sandbox).

use std::collections::BTreeMap;

use dirigent_types::{
    AgentId, AgentSpec, CatalogEntry, CheckItem, InstallMethod, JobView, LintLevel, PathMap, PreflightLevel,
    RegistryAgentView, RegistryInfo, SourcePreference, UpdateOffer,
};
use serde::{Deserialize, Serialize};

/// Body that only names an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRef {
    /// The agent.
    pub agent_id: AgentId,
}

/// Names an install job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRef {
    /// The job.
    pub job_id: String,
}

/// Response of [`crate::routes::CATALOG_LIST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogResponse {
    /// Every entry with status and overrides.
    pub entries: Vec<CatalogEntry>,
    /// The registry snapshot.
    pub registry: RegistryInfo,
    /// Running and recent jobs.
    pub jobs: Vec<JobView>,
}

/// Response of [`crate::routes::CATALOG_REGISTRY`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryListResponse {
    /// The snapshot.
    pub info: RegistryInfo,
    /// Its agents.
    pub agents: Vec<RegistryAgentView>,
}

/// Response of [`crate::routes::JOBS_LIST`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobsResponse {
    /// Running and recent jobs.
    pub jobs: Vec<JobView>,
}

/// Body of [`crate::routes::AGENTS_VALIDATE`] and [`crate::routes::AGENTS_ADD`]. JSON: tagged by `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AddAgentRequest {
    /// An agent of the ACP registry.
    Registry {
        /// Its registry id.
        registry_id: String,
        /// Preferred install method.
        #[serde(default)]
        method: Option<InstallMethod>,
        /// Accept downloads without checksums.
        #[serde(default)]
        accept_unverified: bool,
    },
    /// Pasted distribution JSON.
    Distribution {
        /// New id.
        id: AgentId,
        /// Name.
        name: String,
        /// A registry `distribution` object or a whole registry agent.
        distribution: serde_json::Value,
        /// Version, when the JSON has several.
        #[serde(default)]
        version: Option<String>,
        /// Accept downloads without checksums.
        #[serde(default)]
        accept_unverified: bool,
    },
    /// A command line.
    Command {
        /// New id.
        id: AgentId,
        /// Name.
        name: String,
        /// The command line.
        command_line: String,
        /// Environment.
        #[serde(default)]
        env: BTreeMap<String, String>,
        /// Path rewrite for wrappers.
        #[serde(default)]
        path_map: Option<PathMap>,
        /// Advertise the file-system capability.
        #[serde(default)]
        client_fs: Option<bool>,
    },
}

/// One finding about an agent to add.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lint {
    /// Severity.
    pub level: LintLevel,
    /// What it found.
    pub message: String,
}

/// Response of [`crate::routes::AGENTS_VALIDATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidateResponse {
    /// No errors.
    pub ok: bool,
    /// Errors.
    #[serde(default)]
    pub errors: Vec<String>,
    /// Warnings and errors with their level.
    #[serde(default)]
    pub lints: Vec<Lint>,
    /// The entry it would add.
    #[serde(default)]
    pub preview: Option<AgentSpec>,
}

/// Body of [`crate::routes::AGENTS_UPDATE`]; `None` keeps a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAgentRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// New name.
    #[serde(default)]
    pub name: Option<String>,
    /// Offer for new sessions.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Replacement launch arguments.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Extra environment, plain values.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Secret values; write-only, never returned.
    #[serde(default)]
    pub secrets: Option<BTreeMap<String, String>>,
    /// Which install to prefer.
    #[serde(default)]
    pub source_preference: Option<SourcePreference>,
    /// Forced install method.
    #[serde(default)]
    pub method: Option<InstallMethod>,
}

/// Body of [`crate::routes::AGENTS_INSTALL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// Version; default: the pin or the reviewed version.
    #[serde(default)]
    pub version: Option<String>,
    /// Method; default: the first runnable one.
    #[serde(default)]
    pub method: Option<InstallMethod>,
    /// Accept a version this server's catalog does not ship.
    #[serde(default)]
    pub accept_unreviewed: bool,
    /// Accept a download without checksum.
    #[serde(default)]
    pub accept_unverified: bool,
    /// Must equal the method's confirmation text when it has one.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// Body of [`crate::routes::AGENTS_UNINSTALL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// Version; default: every inactive version.
    #[serde(default)]
    pub version: Option<String>,
    /// Also delete `agents/<id>/home`.
    #[serde(default)]
    pub purge_home: bool,
}

/// Body of [`crate::routes::AGENTS_PIN`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// Version; `None` removes the pin.
    #[serde(default)]
    pub version: Option<String>,
    /// Hide update offers.
    #[serde(default)]
    pub hold: bool,
    /// Must equal `unpin <agent id>` to remove an existing pin.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// Body of [`crate::routes::AGENTS_UPDATES`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatesRequest {
    /// One agent; `None` checks all.
    #[serde(default)]
    pub agent_id: Option<AgentId>,
}

/// One update offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRow {
    /// The agent.
    pub agent_id: AgentId,
    /// The offer.
    pub offer: UpdateOffer,
}

/// Response of [`crate::routes::AGENTS_UPDATES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatesResponse {
    /// Offers.
    pub offers: Vec<UpdateRow>,
    /// When the sources were asked, milliseconds since the Unix epoch.
    pub checked_at_ms: i64,
    /// A source could not be reached.
    pub offline: bool,
}

/// Body of [`crate::routes::AGENTS_PREFLIGHT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// How deep to check.
    pub level: PreflightLevel,
}

/// Body of [`crate::routes::AUTH_AUTHENTICATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthenticateRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// An announced method.
    pub method_id: String,
}

/// Body of [`crate::routes::LOGIN_START`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginStartRequest {
    /// The agent.
    pub agent_id: AgentId,
    /// A `LoginOption::id`.
    pub option_id: String,
}

/// Names a terminal sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRef {
    /// The login.
    pub login_id: String,
}

/// Body of [`crate::routes::LOGIN_INPUT`]; the text is never logged or stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginInputRequest {
    /// The login.
    pub login_id: String,
    /// One line of input.
    pub text: String,
}

/// Response of [`crate::routes::LOGIN_STATUS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginStatus {
    /// Still running.
    pub running: bool,
    /// Outcome once ended.
    #[serde(default)]
    pub ok: Option<bool>,
    /// The last 64 KB of output.
    pub output: String,
}

/// Body of [`crate::routes::SANDBOX_STOP`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRef {
    /// The workspace folder.
    pub cwd: String,
}

/// Response of [`crate::routes::SANDBOX_STATUS`] and [`crate::routes::SANDBOX_CHECK`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxStatus {
    /// Sandboxing is on in the settings.
    pub enabled: bool,
    /// The endpoint answers.
    pub endpoint_ok: bool,
    /// Checks of the endpoint and the mounts.
    #[serde(default)]
    pub checks: Vec<CheckItem>,
    /// Containers Dirigent runs.
    #[serde(default)]
    pub containers: Vec<SandboxContainer>,
}

/// One sandbox container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxContainer {
    /// Container name.
    pub name: String,
    /// Workspace folder.
    pub workspace: String,
    /// Sessions using it.
    pub sessions: usize,
    /// Seconds without a session.
    pub idle_secs: u64,
}
