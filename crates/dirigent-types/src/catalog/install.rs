//! Package install methods, sign-in hints and protocol quirks of catalog entries.

use serde::{Deserialize, Serialize};

/// An npm package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpmSpec {
    /// `@scope/name` or `name`.
    pub package: String,
    /// Exact version.
    pub version: String,
    /// `sha512-<base64>` of the top-level tarball.
    #[serde(default)]
    pub integrity: Option<String>,
    /// Program name; default: from `package.json` `bin`.
    #[serde(default)]
    pub bin: Option<String>,
    /// npm `engines.node` range.
    #[serde(default)]
    pub node: Option<String>,
    /// Package names whose install scripts may run.
    #[serde(default)]
    pub scripts: Vec<String>,
    /// Packages installed alongside.
    #[serde(default)]
    pub companions: Vec<NpmCompanion>,
    /// Text the user must confirm before installing.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// A package installed next to an npm agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpmCompanion {
    /// Package name.
    pub package: String,
    /// Exact version.
    pub version: String,
    /// `sha512-<base64>`.
    #[serde(default)]
    pub integrity: Option<String>,
    /// Program name.
    pub bin: String,
}

/// A Python package installed with uv.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UvSpec {
    /// Package name.
    pub package: String,
    /// Exact version.
    pub version: String,
    /// Python requirement.
    #[serde(default)]
    pub python: Option<String>,
    /// Program name.
    #[serde(default)]
    pub cmd: Option<String>,
    /// Allow building from source.
    #[serde(default)]
    pub allow_build: bool,
}

/// A vendor install script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSpec {
    /// HTTPS URL.
    pub url: String,
    /// SHA-256 of the script, if pinned.
    #[serde(default)]
    pub sha256: Option<String>,
    /// Shell that runs it, for example `sh`.
    pub shell: String,
    /// Arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Program path relative to `agents/<id>/home`.
    pub bin: String,
    /// Arguments of the vendor's updater.
    #[serde(default)]
    pub update_args: Option<Vec<String>>,
    /// Text the user must confirm before installing.
    #[serde(default)]
    pub confirm: Option<String>,
}

/// Sign-in hints for agents that announce nothing themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthHints {
    /// API-key variable names.
    #[serde(default)]
    pub env: Vec<String>,
    /// Terminal sign-in flows.
    #[serde(default)]
    pub terminal: Vec<LoginSpec>,
    /// Documentation of the sign-in.
    #[serde(default)]
    pub docs: Option<String>,
}

/// A terminal sign-in flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginSpec {
    /// Identifier.
    pub id: String,
    /// Label.
    pub label: String,
    /// Arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// `true`: replace the launch arguments; `false`: append to them.
    #[serde(default)]
    pub replace_launch_args: bool,
    /// Needs a full-screen terminal (ENG-06).
    #[serde(default)]
    pub tui: bool,
}

/// Protocol quirks of an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quirks {
    /// `false`: never send `mcpServers`.
    #[serde(default)]
    pub mcp_servers: Option<bool>,
    /// `false`: advertise no file-system capability.
    #[serde(default)]
    pub client_fs: Option<bool>,
    /// Rewrite the session's working directory for wrappers that see another path.
    #[serde(default)]
    pub path_map: Option<PathMap>,
    /// A native program the agent needs next to it.
    #[serde(default)]
    pub requires_native: Option<NativeRequirement>,
}

/// A path prefix rewrite between Dirigent and the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMap {
    /// Prefix as Dirigent sees it.
    pub local: String,
    /// Prefix as the agent sees it.
    pub remote: String,
}

/// A native program an agent needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeRequirement {
    /// Program name.
    pub cmd: String,
    /// Label.
    pub label: String,
    /// Where to get it.
    pub url: String,
}
