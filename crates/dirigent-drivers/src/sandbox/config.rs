//! Sandbox settings, the container specification and the pure function that builds it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::SandboxError;

/// Client certificate files for a TLS-protected TCP engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsPaths {
    /// CA certificate that signed the engine's certificate.
    pub ca: PathBuf,
    /// Client certificate.
    pub cert: PathBuf,
    /// Client private key.
    pub key: PathBuf,
}

/// A validated container endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A rootless Podman or Docker unix socket.
    Unix(PathBuf),
    /// A TCP engine, with TLS client certificates when configured.
    Tcp {
        /// `host:port` as written after `tcp://`.
        addr: String,
        /// Client certificates; `None` only when plain TCP was explicitly allowed.
        tls: Option<TlsPaths>,
    },
    /// An engine reached over SSH; `user@host` as written after `ssh://`.
    Ssh(String),
}

/// Operator settings for the sandbox (the `sandbox` section of Settings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxConfig {
    /// Endpoint URL: `unix://`, `tcp://` or `ssh://`.
    pub endpoint: String,
    /// Client certificates for `tcp://`.
    pub tls: Option<TlsPaths>,
    /// Allows `tcp://` without TLS. Off by default.
    pub allow_plain_tcp: bool,
    /// Allows the well-known host socket paths. Off by default; the UI warns while it is on.
    pub allow_host_socket_override: bool,
    /// Image the workspace container runs.
    pub image: String,
    /// The engine is Podman: adds `--userns=keep-id` so the workspace keeps its owner.
    pub podman: bool,
    /// Network mode; only `bridge` is accepted.
    pub network: String,
    /// Memory limit in bytes.
    pub memory_bytes: i64,
    /// CPU limit in units of 1e-9 CPU.
    pub nano_cpus: i64,
    /// Process limit.
    pub pids_limit: i64,
    /// A container with no busy turn is stopped and removed after this many idle minutes.
    pub idle_minutes: u64,
    /// Read-only install roots of agents, mounted next to the workspace.
    pub install_roots: Vec<PathBuf>,
}

impl SandboxConfig {
    /// Settings with the given endpoint and image and the default limits.
    pub fn new(endpoint: impl Into<String>, image: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            tls: None,
            allow_plain_tcp: false,
            allow_host_socket_override: false,
            image: image.into(),
            podman: false,
            network: "bridge".to_owned(),
            memory_bytes: 2 * 1024 * 1024 * 1024,
            nano_cpus: 2_000_000_000,
            pids_limit: 512,
            idle_minutes: 30,
            install_roots: Vec::new(),
        }
    }
}

/// The host paths a container gets: the workspace (read-write, same path inside) and install roots (read-only).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Mounts {
    /// The workspace directory.
    pub workspace: PathBuf,
    /// Install roots of agents, mounted read-only.
    pub install_roots: Vec<PathBuf>,
}

/// The container to create, in engine-neutral form. The `bollard` engine maps it to the Engine API body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerSpec {
    /// Container name.
    pub name: String,
    /// Image.
    pub image: String,
    /// Labels; the instance and the workspace are always set.
    pub labels: BTreeMap<String, String>,
    /// Binds as `source:target:mode`.
    pub binds: Vec<String>,
    /// Working directory inside the container (the workspace path).
    pub workdir: String,
    /// Runs an init process as PID 1.
    pub init: bool,
    /// Capabilities dropped; always all of them.
    pub cap_drop: Vec<String>,
    /// Security options.
    pub security_opt: Vec<String>,
    /// Read-only root filesystem.
    pub read_only: bool,
    /// Tmpfs mount targets.
    pub tmpfs: Vec<String>,
    /// Network mode.
    pub network: String,
    /// Memory limit in bytes.
    pub memory_bytes: i64,
    /// CPU limit in 1e-9 CPU.
    pub nano_cpus: i64,
    /// Process limit.
    pub pids_limit: i64,
    /// Podman user namespace mode, when the engine is Podman.
    pub userns: Option<String>,
    /// Always false; the spec has no field that could enable it.
    pub privileged: bool,
    /// Command that keeps the container alive between turns.
    pub cmd: Vec<String>,
}

/// Builds the container specification for one workspace. Pure: no engine, no filesystem.
///
/// Rejects host networking and any network mode other than `bridge`.
pub fn build_spec(
    cfg: &SandboxConfig,
    name: &str,
    instance: &str,
    mounts: &Mounts,
) -> Result<ContainerSpec, SandboxError> {
    if cfg.network != "bridge" {
        return Err(SandboxError::Config(format!("network mode `{}` is not allowed", cfg.network)));
    }
    let ws = mounts.workspace.display().to_string();
    let mut binds = vec![format!("{ws}:{ws}:rw")];
    for root in &mounts.install_roots {
        let p = root.display().to_string();
        binds.push(format!("{p}:{p}:ro"));
    }
    let mut labels = BTreeMap::new();
    labels.insert("dirigent.instance".to_owned(), instance.to_owned());
    labels.insert("dirigent.workspace".to_owned(), ws.clone());
    Ok(ContainerSpec {
        name: name.to_owned(),
        image: cfg.image.clone(),
        labels,
        binds,
        workdir: ws,
        init: true,
        cap_drop: vec!["ALL".to_owned()],
        security_opt: vec!["no-new-privileges".to_owned()],
        read_only: true,
        tmpfs: vec!["/tmp".to_owned()],
        network: "bridge".to_owned(),
        memory_bytes: cfg.memory_bytes,
        nano_cpus: cfg.nano_cpus,
        pids_limit: cfg.pids_limit,
        userns: cfg.podman.then(|| "keep-id".to_owned()),
        privileged: false,
        cmd: vec!["sleep".to_owned(), "infinity".to_owned()],
    })
}
