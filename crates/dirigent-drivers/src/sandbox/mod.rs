//! Sandbox containers for agent workspaces, driven through the Docker Engine API (ADR 0002).
//!
//! [`SandboxManager`] keeps one container per workspace. It talks to the container engine only through the
//! [`Engine`] trait; the production implementation wraps `bollard` and is compiled with the `sandbox` cargo
//! feature. Tests use an in-memory engine, so they never reach a real Docker or Podman daemon.

pub mod config;
pub mod engine;
pub mod manager;
pub mod validate;

pub use config::{ContainerSpec, Endpoint, Mounts, SandboxConfig, TlsPaths, build_spec};
#[cfg(feature = "sandbox")]
pub use engine::BollardEngine;
pub use engine::{Clock, ContainerState, Engine, ExecSpec, ExecStream, Listed, SystemClock};
pub use manager::{CheckItem, ContainerInfo, SandboxManager, SandboxStatus};
pub use validate::{validate_endpoint, validate_mount};

/// Errors of the sandbox manager. Engine text is kept as given by the engine; it never contains secrets.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SandboxError {
    /// The configured endpoint is refused or malformed.
    #[error("sandbox endpoint refused: {0}")]
    Endpoint(String),
    /// A workspace or install mount is refused.
    #[error("sandbox mount refused: {0}")]
    Mount(String),
    /// The container configuration asks for something the sandbox never allows (host network, privileged).
    #[error("sandbox configuration refused: {0}")]
    Config(String),
    /// The engine failed to create the container; `stderr` is the engine's message.
    #[error("sandbox container could not be created: {stderr}")]
    Create {
        /// The engine's error text.
        stderr: String,
    },
    /// The engine failed another request.
    #[error("sandbox engine error: {0}")]
    Engine(String),
    /// This build cannot do the request (for example `bollard` is not compiled in, or no SSH transport).
    #[error("not supported: {0}")]
    Unsupported(String),
}
