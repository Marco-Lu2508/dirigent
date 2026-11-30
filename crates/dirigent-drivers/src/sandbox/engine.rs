//! The container engine boundary. [`Engine`] is what the manager needs; the `bollard` adapter exists only with the
//! `sandbox` cargo feature. Tests implement [`Engine`] in memory.

use std::time::Instant;

use futures::future::BoxFuture;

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
pub use bollard_engine::BollardEngine;
