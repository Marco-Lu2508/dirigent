//! The container engine boundary. [`Engine`] is what the manager needs; the `bollard` adapter exists only with the
//! `sandbox` cargo feature. Tests implement [`Engine`] in memory.

use std::path::PathBuf;
use std::pin::Pin;
use std::time::Instant;

use dirigent_acp::AgentLifecycle;
use futures::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncWrite};

use super::SandboxError;
use super::config::ContainerSpec;

/// State of a container as the engine reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerState {
    /// Created but not started.
    Created,
    /// Running.
    Running,
    /// Stopped or exited.
    Exited,
}

/// One container found by label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Container name.
    pub name: String,
    /// The workspace label value.
    pub workspace: String,
    /// State at the time of listing.
    pub state: ContainerState,
}

/// A command to run in a container.
#[derive(Clone, PartialEq, Eq)]
pub struct ExecSpec {
    /// Working directory inside the container.
    pub cwd: PathBuf,
    /// The program.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Environment variables for the program; the values may be secrets.
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for ExecSpec {
    /// Prints the names of the environment variables only: the values may be secrets.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.env.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("ExecSpec")
            .field("cwd", &self.cwd)
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &names)
            .finish()
    }
}

/// The raw byte streams of a command running in a container, without a terminal in between.
pub struct ExecStream {
    /// What the program writes (its stdout).
    pub reader: Pin<Box<dyn AsyncRead + Send>>,
    /// What the program reads (its stdin).
    pub writer: Pin<Box<dyn AsyncWrite + Send>>,
    /// The program's stderr, when the engine separates it.
    pub stderr: Option<Pin<Box<dyn AsyncRead + Send>>>,
    /// How the program ends and how to kill it.
    pub lifecycle: Box<dyn AgentLifecycle>,
}

/// Container operations the manager needs. Every method is scoped to containers this manager created; the
/// `instance` argument selects the ones labelled with this Dirigent instance.
pub trait Engine: Send + Sync + 'static {
    /// Containers labelled with `instance`.
    fn list(&self, instance: &str) -> BoxFuture<'_, Result<Vec<Listed>, SandboxError>>;
    /// Creates a container from the spec. A failure returns [`SandboxError::Create`].
    fn create(&self, spec: ContainerSpec) -> BoxFuture<'_, Result<(), SandboxError>>;
    /// Starts a created container.
    fn start(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>>;
    /// Stops a running container.
    fn stop(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>>;
    /// Removes a stopped container.
    fn remove(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>>;
    /// Runs a command in a running container and returns its raw streams. An engine that cannot (the default)
    /// answers [`SandboxError::Unsupported`]. `BollardEngine` implements it through the Engine API.
    fn exec(&self, name: &str, spec: ExecSpec) -> BoxFuture<'_, Result<ExecStream, SandboxError>> {
        let _ = (name, spec);
        Box::pin(async { Err(SandboxError::Unsupported("running a command in a container".to_owned())) })
    }
}

/// The time source of idle reaping. Injected so tests control time.
pub trait Clock: Send + Sync + 'static {
    /// The current instant.
    fn now(&self) -> Instant;
}

/// The system clock.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

#[cfg(feature = "sandbox")]
mod bollard_engine;
#[cfg(feature = "sandbox")]
mod bollard_exec;
#[cfg(feature = "sandbox")]
mod bollard_exec_lifecycle;

#[cfg(feature = "sandbox")]
pub use bollard_engine::BollardEngine;
