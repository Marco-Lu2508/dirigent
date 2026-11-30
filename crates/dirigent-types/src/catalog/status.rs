//! Install, health and sign-in status of catalog entries as the UI sees it, and the per-agent overrides.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::AgentId;

/// An install method, as status and requests name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    /// A downloaded archive.
    Binary,
    /// An npm package.
    Npm,
    /// A Python package through uv.
    Uv,
    /// A vendor install script.
    Script,
    /// A user-managed install found on the system.
    System,
}

/// How an install's integrity is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecksumState {
    /// A hash from the publisher or the registry.
    Publisher,
    /// A hash a Dirigent maintainer computed.
    Maintainer,
    /// Recorded on first use.
    Recorded,
    /// No hash; refused unless accepted.
    None,
}

/// Whether an agent can run here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    /// Installed and passed its checks; `AgentInfo::available` is true exactly then.
    Ready,
    /// Not installed.
    NeedsInstall,
    /// Its runtime (Node.js, uv) is missing.
    NeedsRuntime,
    /// Not available for this platform.
    Unsupported,
    /// Installed but failing; the checks say why.
    Broken,
}

/// Whether an agent is signed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthState {
    /// Not checked yet.
    Unknown,
    /// The agent needs no sign-in.
    NotRequired,
    /// Signed in.
    Authenticated,
    /// Signed out.
    Unauthenticated,
}

/// Where the launched program comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchOrigin {
    /// A managed install.
    Managed,
    /// A user-managed install.
    System,
    /// A command entry.
    Command,
}

/// Which install to prefer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourcePreference {
    /// Managed if installed, else system.
    #[default]
    Auto,
    /// Managed only.
    Managed,
    /// System only.
    System,
}

/// How deep a health check goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreflightLevel {
    /// Files and runtimes only.
    Local,
    /// `--version`.
    Probe,
    /// The ACP `initialize` handshake.
    Handshake,
    /// A probe session that reads controls and sign-in state.
    Session,
}

/// An install method runnable on this host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodView {
    /// The method.
    pub method: InstallMethod,
    /// Version it installs.
    #[serde(default)]
    pub version: Option<String>,
    /// Download size.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// Integrity.
    pub checksum: ChecksumState,
    /// Text the user must confirm.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// A newer version on offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateOffer {
    /// Version.
    pub version: String,
    /// Shipped by this server's catalog; others need `accept_unreviewed`.
    pub reviewed: bool,
    /// Release channel.
    #[serde(default)]
    pub channel: Option<String>,
}

/// Outcome of one health check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    /// Passed.
    Pass,
    /// Passed with a warning.
    Warn,
    /// Failed.
    Fail,
    /// Not run.
    Skip,
}

/// One health check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckItem {
    /// Identifier: `platform`, `runtime`, `installed`, `integrity`, `exec`, `native`, `disk`, `sandbox`,
    /// `handshake`, `auth`.
    pub id: String,
    /// Outcome.
    pub status: CheckStatus,
    /// What it found.
    pub message: String,
    /// What would fix it.
    #[serde(default)]
    pub fix: Option<Fix>,
}

/// A fix the UI can offer for a failed check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Fix {
    /// Install the agent.
    Install,
    /// Install a runtime.
    InstallRuntime {
        /// The runtime.
        runtime: String,
    },
    /// Open a page.
    OpenUrl {
        /// The page.
        url: String,
    },
    /// Sign in.
    SignIn,
    /// Set an environment variable.
    SetEnv {
        /// Its name.
        name: String,
    },
    /// Check again.
    Refresh,
}

/// How a sign-in option works.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LoginKind {
    /// ACP `authenticate` with an agent method.
    AcpAgent,
    /// An ACP terminal method, run in the login runner.
    AcpTerminal,
    /// A terminal flow the catalog declares.
    Terminal,
    /// An API key in an environment variable.
    Env {
        /// The variable.
        name: String,
    },
    /// Documentation only.
    Docs {
        /// The page.
        url: String,
    },
}

/// One way to sign in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginOption {
    /// Identifier, sent as `LoginStartRequest::option_id`.
    pub id: String,
    /// Label.
    pub label: String,
    /// How it works.
    pub kind: LoginKind,
    /// Description.
    #[serde(default)]
    pub description: Option<String>,
    /// Needs a full-screen terminal; disabled until ENG-06.
    #[serde(default)]
    pub tui: bool,
}

/// Status of one catalog entry on this host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentStatus {
    /// The agent.
    pub agent_id: AgentId,
    /// Whether it can run.
    pub availability: Availability,
    /// Whether it is signed in.
    pub auth: AuthState,
    /// Where the launched program comes from.
    #[serde(default)]
    pub origin: Option<LaunchOrigin>,
    /// Installed version.
    #[serde(default)]
    pub installed_version: Option<String>,
    /// The effective pin.
    #[serde(default)]
    pub pinned_version: Option<String>,
    /// A newer version on offer.
    #[serde(default)]
    pub update: Option<UpdateOffer>,
    /// Methods runnable on this host, in order.
    #[serde(default)]
    pub methods: Vec<MethodView>,
    /// Health checks.
    #[serde(default)]
    pub checks: Vec<CheckItem>,
    /// Ways to sign in.
    #[serde(default)]
    pub login: Vec<LoginOption>,
    /// Last check, milliseconds since the Unix epoch.
    #[serde(default)]
    pub checked_at_ms: Option<i64>,
}

/// Per-agent overrides the user set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentState {
    /// Offered for new sessions.
    pub enabled: bool,
    /// Pinned version.
    #[serde(default)]
    pub pinned_version: Option<String>,
    /// Hide update offers.
    #[serde(default)]
    pub hold: bool,
    /// Which install to prefer.
    #[serde(default)]
    pub source_preference: SourcePreference,
    /// Forced install method.
    #[serde(default)]
    pub method: Option<InstallMethod>,
    /// Replacement launch arguments.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Extra environment, plain values only.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Names of secret variables; their values never leave the server.
    #[serde(default)]
    pub secret_names: Vec<String>,
}

/// An authentication method the agent announced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthMethodView {
    /// Identifier, sent to ACP `authenticate`.
    pub id: String,
    /// Name.
    pub name: String,
    /// Description.
    #[serde(default)]
    pub description: Option<String>,
    /// Runs in a terminal instead of through `authenticate`.
    pub terminal: bool,
}

/// Sign-in state and options of an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthInfo {
    /// State.
    pub state: AuthState,
    /// Methods the agent announced.
    pub methods: Vec<AuthMethodView>,
    /// Every way to sign in.
    pub login: Vec<LoginOption>,
    /// The agent supports logout.
    pub can_logout: bool,
}
