//! Catalog entries: what an agent is, how to install it, launch it and sign in. Stored in SQLite, embedded as
//! JSON Lines, sent to the UI. Unknown fields are ignored so newer data still parses.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::install::{AuthHints, NpmSpec, Quirks, ScriptSpec, UvSpec};
use crate::agent::AgentProtocol;
use crate::ids::AgentId;

/// One catalog entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSpec {
    /// Identifier; also the history source id.
    pub id: AgentId,
    /// Name.
    pub name: String,
    /// Description.
    #[serde(default)]
    pub description: String,
    /// How Dirigent talks to it.
    pub protocol: AgentProtocol,
    /// Where the entry came from.
    pub source: AgentSource,
    /// Id in the ACP registry.
    #[serde(default)]
    pub registry_id: Option<String>,
    /// Registry ids folded into this built-in.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Documentation and source links.
    pub links: Links,
    /// Licence (SPDX id or `proprietary`).
    #[serde(default)]
    pub license: Option<String>,
    /// Who publishes it.
    pub trust: Trust,
    /// Managed install methods, in order of preference.
    #[serde(default)]
    pub install: Vec<InstallSpec>,
    /// How to find a user-managed install.
    #[serde(default)]
    pub system: Option<SystemSpec>,
    /// How to start it.
    pub launch: Launch,
    /// Sign-in hints.
    #[serde(default)]
    pub auth: AuthHints,
    /// Protocol quirks.
    #[serde(default)]
    pub quirks: Quirks,
    /// Date of the last data review, `YYYY-MM-DD`.
    #[serde(default)]
    pub verified: Option<String>,
    /// Notes for maintainers; never shown.
    #[serde(default)]
    pub todo: Vec<String>,
}

/// Where a catalog entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSource {
    /// Shipped with Dirigent.
    Builtin,
    /// Imported from the ACP registry.
    Registry,
    /// Pasted distribution JSON.
    Distribution,
    /// A command line the user entered.
    Command,
    /// The operator's `agents.toml`.
    File,
}

/// Who publishes an agent. No default: data must say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    /// The protocol's own organisation.
    Official,
    /// The model vendor.
    Vendor,
    /// A third party.
    Community,
    /// The user.
    User,
}

/// Who computed a binary's checksums.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecksumBy {
    /// The publisher or the registry.
    #[default]
    Publisher,
    /// A Dirigent maintainer.
    Maintainer,
}

/// Archive format of a binary download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArchiveFormat {
    /// Gzipped tar.
    #[serde(rename = "tar.gz")]
    TarGz,
    /// Bzip2-compressed tar.
    #[serde(rename = "tar.bz2")]
    TarBz2,
    /// Zip.
    #[serde(rename = "zip")]
    Zip,
    /// The file itself.
    #[serde(rename = "raw")]
    Raw,
}

/// Severity of a lint about an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LintLevel {
    /// Shown, does not block.
    Warn,
    /// Blocks adding the entry.
    Error,
}

/// Documentation and source links.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Links {
    /// Documentation.
    pub docs: String,
    /// Source repository.
    #[serde(default)]
    pub repository: Option<String>,
}

/// How to start an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    /// Program, for command entries; otherwise derived from the install.
    #[serde(default)]
    pub program: Option<String>,
    /// Arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment; values may contain `{install_dir}`.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// How to detect a user-managed install.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemSpec {
    /// Program name on `PATH`.
    #[serde(default)]
    pub cmd: Option<String>,
    /// Arguments; default: `launch.args`.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Extra folders to look in; `~` allowed.
    #[serde(default)]
    pub probe_dirs: Vec<String>,
    /// Where the vendor's install instructions are.
    #[serde(default)]
    pub install_url: Option<String>,
    /// Arguments of the vendor's updater.
    #[serde(default)]
    pub update_args: Option<Vec<String>>,
}

/// A managed install method. JSON: tagged by `method`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum InstallSpec {
    /// A downloaded archive.
    Binary(BinarySpec),
    /// An npm package.
    Npm(NpmSpec),
    /// A Python package through uv.
    Uv(UvSpec),
    /// A vendor install script.
    Script(ScriptSpec),
}

/// A downloaded archive per platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinarySpec {
    /// Version.
    pub version: String,
    /// Downloads by platform key (`linux-x86_64`, `linux-aarch64-musl`, `darwin-aarch64`, ...).
    pub targets: BTreeMap<String, BinaryTarget>,
    /// Who computed the checksums.
    #[serde(default)]
    pub checksum_by: ChecksumBy,
}

/// One platform's download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryTarget {
    /// HTTPS URL.
    pub url: String,
    /// SHA-256, 64 lowercase hex digits.
    #[serde(default)]
    pub sha256: Option<String>,
    /// Archive format.
    pub format: ArchiveFormat,
    /// Path of the program inside the unpacked tree.
    pub cmd: String,
    /// Replaces `launch.args` for this platform.
    #[serde(default)]
    pub args: Option<Vec<String>>,
}
