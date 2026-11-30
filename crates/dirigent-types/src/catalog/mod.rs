//! The agent catalog (AGT-02, AGT-03): entries, install jobs, sign-in, and the events that announce changes.

mod install;
mod spec;
mod status;

use serde::{Deserialize, Serialize};

pub use install::{
    AuthHints, LoginSpec, NativeRequirement, NpmCompanion, NpmSpec, PathMap, Quirks, ScriptSpec, UvSpec,
};
pub use spec::{
    AgentSource, AgentSpec, ArchiveFormat, BinarySpec, BinaryTarget, ChecksumBy, InstallSpec, Launch, Links,
    LintLevel, SystemSpec, Trust,
};
pub use status::{
    AgentState, AgentStatus, AuthInfo, AuthMethodView, AuthState, Availability, CheckItem, CheckStatus,
    ChecksumState, Fix, InstallMethod, LaunchOrigin, LoginKind, LoginOption, MethodView, PreflightLevel,
    SourcePreference, UpdateOffer,
};

use crate::agent::AgentInfo;
use crate::ids::AgentId;

/// Everything the agents page shows about one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    /// The agent as sessions see it.
    pub info: AgentInfo,
    /// Its catalog data.
    pub spec: AgentSpec,
    /// Its status on this host.
    pub status: AgentStatus,
    /// The user's overrides.
    pub state: AgentState,
    /// Whether the user may edit or remove it (built-ins can only be disabled).
    pub editable: bool,
}

/// State of the registry snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryInfo {
    /// When it was fetched, milliseconds since the Unix epoch.
    #[serde(default)]
    pub fetched_at_ms: Option<i64>,
    /// Agents in it.
    pub count: usize,
    /// The last refresh could not reach the registry; the snapshot is used.
    pub offline: bool,
    /// Why the last refresh failed.
    #[serde(default)]
    pub error: Option<String>,
}

/// A registry agent as the add dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
pub struct RegistryAgentView {
    /// Registry id.
    pub registry_id: String,
    /// Name.
    pub name: String,
    /// Description.
    pub description: String,
    /// Version.
    pub version: String,
    /// Licence.
    #[serde(default)]
    pub license: Option<String>,
    /// Website.
    #[serde(default)]
    pub website: Option<String>,
    /// Install methods it offers.
    pub methods: Vec<InstallMethod>,
    /// Whether one of them runs on this host.
    pub runs_here: bool,
    /// The built-in that already covers it.
    #[serde(default)]
    pub built_in_as: Option<AgentId>,
    /// Already added.
    pub added: bool,
    /// Its downloads carry checksums.
    pub has_checksums: bool,
}

/// What an install job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Install.
    Install,
    /// Update.
    Update,
    /// Uninstall.
    Uninstall,
    /// Fill a seed directory.
    Prefetch,
}

/// State of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting for a slot.
    Queued,
    /// Running.
    Running,
    /// Done.
    Succeeded,
    /// Failed.
    Failed,
    /// Cancelled.
    Cancelled,
}

/// Step of a running job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPhase {
    /// Choosing method and version.
    Resolve,
    /// Installing a runtime.
    Runtime,
    /// Downloading.
    Download,
    /// Checking hashes.
    Verify,
    /// Unpacking.
    Extract,
    /// Installing.
    Install,
    /// Running install scripts.
    Scripts,
    /// Checking the result.
    Check,
}

/// An install job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobView {
    /// Identifier.
    pub job_id: String,
    /// The agent.
    pub agent_id: AgentId,
    /// What it does.
    pub kind: JobKind,
    /// State.
    pub state: JobState,
    /// Step.
    #[serde(default)]
    pub phase: Option<JobPhase>,
    /// Bytes done.
    pub bytes_done: u64,
    /// Bytes in total, if known.
    #[serde(default)]
    pub bytes_total: Option<u64>,
    /// Progress text.
    #[serde(default)]
    pub message: Option<String>,
    /// Why it failed.
    #[serde(default)]
    pub error: Option<String>,
    /// Start, milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// End.
    #[serde(default)]
    pub finished_at_ms: Option<i64>,
}

/// Output of a running terminal sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LoginEvent {
    /// Text, ANSI sequences removed.
    Output {
        /// The login.
        login_id: String,
        /// The text.
        text: String,
    },
    /// A link the user should open.
    Link {
        /// The login.
        login_id: String,
        /// The link (`http` or `https`).
        url: String,
    },
    /// The login ended.
    Finished {
        /// The login.
        login_id: String,
        /// Whether it succeeded.
        ok: bool,
        /// Final message.
        message: String,
    },
}

/// A change in the catalog, carried by `GlobalEvent::Catalog`. Entries and jobs carry their full new state.
/// JSON: `{"type": ..., "data": ...}` (adjacent, because `LoginEvent` uses the `type` key itself).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum CatalogEvent {
    /// An entry was added or changed (boxed: the largest payload).
    Agent(Box<CatalogEntry>),
    /// An entry was removed.
    AgentRemoved {
        /// The agent.
        agent_id: AgentId,
    },
    /// A job changed; at most four per second per job, the final state always.
    Job(JobView),
    /// The registry snapshot changed.
    Registry(RegistryInfo),
    /// A sign-in produced output or ended.
    Login(LoginEvent),
    /// Many entries changed at once; refetch `catalog/list`.
    Reload,
}
