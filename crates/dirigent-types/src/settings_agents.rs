//! Settings sections of the agent catalog and the sandbox (P1-A4), part of [`crate::Settings`].
//!
//! Server-side validators run on these sections before a patch is accepted: URL and SSRF rules for the
//! catalog (CAT-13), the endpoint rules of ADR 0002 for the sandbox (CAT-15).

use serde::{Deserialize, Serialize};

/// Agent catalog: registry, mirrors, updates, download limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogSettings {
    /// Registry index URL; `None` uses the public ACP registry.
    pub registry_url: Option<String>,
    /// Artifact and package mirrors.
    pub mirror: CatalogMirror,
    /// When to look for agent updates. Default: when the agents page opens.
    pub update_check: UpdateCheck,
    /// Where Node.js and uv come from. Default: managed downloads.
    pub runtimes: RuntimeSource,
    /// Installed versions kept per agent after an update, for offline rollback. Default 2.
    pub keep_versions: u32,
    /// Download cache budget in bytes. Default 2 GiB.
    pub cache_max_bytes: u64,
    /// Largest single download in bytes. Default 1 GiB.
    pub max_download_bytes: u64,
    /// Read-only seed directories searched before the network.
    pub seed_dirs: Vec<String>,
    /// Users may add registry, distribution and command-line agents. Default `true`.
    pub allow_custom: bool,
}

impl Default for CatalogSettings {
    fn default() -> Self {
        Self {
            registry_url: None,
            mirror: CatalogMirror::default(),
            update_check: UpdateCheck::default(),
            runtimes: RuntimeSource::default(),
            keep_versions: 2,
            cache_max_bytes: 2 * 1024 * 1024 * 1024,
            max_download_bytes: 1024 * 1024 * 1024,
            seed_dirs: Vec::new(),
            allow_custom: true,
        }
    }
}

/// Artifact and package mirrors. Hashes are still checked after a rewrite.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CatalogMirror {
    /// URL prefix rewrites, applied in order.
    pub rewrites: Vec<UrlRewrite>,
    /// npm registry URL.
    pub npm_registry: Option<String>,
    /// uv package index URL.
    pub uv_index: Option<String>,
    /// Allow plain http for loopback and private hosts.
    pub allow_http: bool,
}

/// One URL prefix rewrite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UrlRewrite {
    /// Prefix to replace.
    pub from: String,
    /// Replacement.
    pub to: String,
}

/// When to look for agent updates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCheck {
    /// When the agents page opens (cached for 6 hours).
    #[default]
    OnOpen,
    /// Never; no update request leaves the server.
    Never,
}

/// Where Node.js and uv come from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeSource {
    /// Dirigent downloads pinned, checksummed runtimes.
    #[default]
    Managed,
    /// Use `node`, `npm` and `uv` from `PATH`.
    System,
}

/// Sandbox containers (AGT-07), driven through a configured container endpoint (ADR 0002).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct SandboxSettings {
    /// Whether new sessions run in a sandbox; `CreateSessionRequest::sandbox` overrides it per session.
    pub mode: SandboxMode,
    /// Container engine endpoint: `unix:///run/user/1000/podman/podman.sock` or `tcp://host:2376` with TLS
    /// files under `<data dir>/secrets/sandbox/`.
    pub endpoint: Option<String>,
    /// Operator override that allows the host's Docker socket; the UI warns while it is set. Default `false`.
    pub allow_host_socket: bool,
    /// Allow `tcp://` without TLS to a non-loopback host. Default `false`.
    pub allow_plain_tcp: bool,
    /// Container image.
    pub image: Option<String>,
    /// Network: `bridge` (default), `none` or a named network; `host` is refused.
    pub network: String,
    /// Memory limit, for example `4g`.
    pub memory: Option<String>,
    /// CPU limit, for example `2` or `1.5`.
    pub cpus: Option<String>,
    /// Process limit.
    pub pids: Option<u32>,
    /// `uid:gid` the agent runs as.
    pub user: Option<String>,
    /// Read-only root file system. Default `true`.
    pub read_only_rootfs: bool,
    /// Minutes without a session before a container is removed. Default 30.
    pub idle_minutes: u32,
    /// Platform key of the image; default: the host's.
    pub platform: Option<String>,
}

impl Default for SandboxSettings {
    fn default() -> Self {
        Self {
            mode: SandboxMode::default(),
            endpoint: None,
            allow_host_socket: false,
            allow_plain_tcp: false,
            image: None,
            network: "bridge".to_owned(),
            memory: None,
            cpus: None,
            pids: None,
            user: None,
            read_only_rootfs: true,
            idle_minutes: 30,
            platform: None,
        }
    }
}

/// Whether new sessions run in a sandbox.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxMode {
    /// On the host.
    #[default]
    Off,
    /// In the workspace's container.
    On,
}
