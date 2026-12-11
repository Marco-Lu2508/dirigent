//! The agent directory: what sessions ask to find and start an agent. It merges the drivers that are configured
//! one by one (Prime, Hermes, the agents file's own drivers) with the catalog's entries.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use dirigent_drivers::acp::{AcpAgentConfig, AcpDriver};
use dirigent_drivers::{AgentDriver, StartSession};
use dirigent_protocol::api::ErrorCode;
use dirigent_types::{AgentId, AgentInfo};
use futures::future::BoxFuture;

use super::sandbox::{SandboxAttach, SandboxHub};
use super::service::CatalogService;
use crate::error::HttpError;

/// Why an agent cannot be started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DirectoryError {
    /// No agent has this id.
    #[error("agent not found: {0}")]
    NotFound(AgentId),
    /// The agent exists but cannot run now: disabled, not installed, command missing.
    #[error("{0}")]
    Unavailable(String),
    /// Something else went wrong; the text is safe to log.
    #[error("{0}")]
    Internal(String),
}

impl From<DirectoryError> for HttpError {
    fn from(err: DirectoryError) -> Self {
        match err {
            DirectoryError::NotFound(_) => Self::new(ErrorCode::NotFound, "agent not found"),
            DirectoryError::Unavailable(why) => Self::new(ErrorCode::AgentUnavailable, why),
            DirectoryError::Internal(why) => {
                tracing::error!(error = %why, "agent directory failed");
                Self::internal()
            }
        }
    }
}

/// What a session needs to start: the driver and the start parameters.
pub struct PreparedAgent {
    /// The driver to start the session with.
    pub driver: Arc<dyn AgentDriver>,
    /// The start parameters: working directory and environment. The caller adds resume and profile.
    pub start: StartSession,
    /// The driver starts before the session exists: its sign-in and container errors answer the create request
    /// and the agent's stored picks are applied. Catalog agents are eager; fixed drivers start in the background.
    pub eager: bool,
    /// The reason this session runs unsandboxed on the host although sandboxing is the default, when that
    /// happened. The session manager logs it loudly and writes it into the session as a notice; `None` when
    /// the session is sandboxed or the operator opted out of the default explicitly.
    pub sandbox_fallback: Option<String>,
}

/// Finds agents and prepares them for a session.
pub trait AgentDirectory: Send + Sync {
    /// Every agent, with `available` from the last health check.
    fn list(&self) -> Vec<AgentInfo>;

    /// Resolves how to start `id` in `cwd`. `sandbox` is the request's override of `sandbox.mode`: a catalog agent
    /// then runs in the workspace's container; a fixed driver cannot and ignores it.
    ///
    /// # Errors
    ///
    /// [`DirectoryError::NotFound`] for an unknown id, [`DirectoryError::Unavailable`] when it cannot run.
    fn prepare<'a>(
        &'a self,
        id: &'a AgentId,
        cwd: &'a Path,
        sandbox: Option<bool>,
    ) -> BoxFuture<'a, Result<PreparedAgent, DirectoryError>>;

    /// The driver of `id` for paths that need it outside a new session (resume, fork, admin, history).
    fn driver(&self, id: &AgentId) -> Option<Arc<dyn AgentDriver>>;

    /// The driver of `id` for starting a stored session again (resume, fork, re-attach), honouring the
    /// sandbox choice the session was created with: a catalog agent that ran in the workspace's container
    /// comes back attached to a container, never as a plain host process. The default ignores `sandbox`
    /// (a fixed driver has no container mode); the catalog directory overrides it. `None` when the agent
    /// is unknown or the sandbox it asks for cannot be provided — never a silently unsandboxed driver.
    fn driver_for(&self, id: &AgentId, _sandbox: Option<bool>) -> Option<Arc<dyn AgentDriver>> {
        self.driver(id)
    }

    /// The drivers that exist independently of sessions (long-lived services, events). Catalog entries have none.
    fn fixed_drivers(&self) -> Vec<Arc<dyn AgentDriver>>;
}

/// A directory over drivers that were configured one by one. Every agent is as available as its driver says.
pub struct FixedDirectory {
    drivers: Vec<Arc<dyn AgentDriver>>,
}

impl FixedDirectory {
    /// A directory over `drivers`; a later driver with the same id wins.
    #[must_use]
    pub fn new(drivers: Vec<Arc<dyn AgentDriver>>) -> Self {
        Self { drivers }
    }

    fn find(&self, id: &AgentId) -> Option<&Arc<dyn AgentDriver>> {
        self.drivers.iter().rev().find(|driver| driver.info().id == *id)
    }
}

impl AgentDirectory for FixedDirectory {
    fn list(&self) -> Vec<AgentInfo> {
        self.drivers.iter().map(|driver| driver.info().clone()).collect()
    }

    fn prepare<'a>(
        &'a self,
        id: &'a AgentId,
        cwd: &'a Path,
        sandbox: Option<bool>,
    ) -> BoxFuture<'a, Result<PreparedAgent, DirectoryError>> {
        Box::pin(async move {
            let driver = self.find(id).ok_or_else(|| DirectoryError::NotFound(id.clone()))?;
            if !driver.info().available {
                return Err(DirectoryError::Unavailable("agent is not available".to_owned()));
            }
            // Stamp the sandbox choice the session carries so the driver start records it (a fixed driver
            // cannot containerise, but resume/fork observability and future drivers read it here).
            let mut start = StartSession::new(cwd);
            start.sandbox = sandbox;
            Ok(PreparedAgent { driver: Arc::clone(driver), start, eager: false, sandbox_fallback: None })
        })
    }

    fn driver(&self, id: &AgentId) -> Option<Arc<dyn AgentDriver>> {
        self.find(id).cloned()
    }

    fn fixed_drivers(&self) -> Vec<Arc<dyn AgentDriver>> {
        self.drivers.clone()
    }
}

/// The server's directory: fixed drivers first, then the catalog's entries whose id no fixed driver has.
pub struct CatalogDirectory {
    fixed: FixedDirectory,
    catalog: Arc<CatalogService>,
    sandbox: Option<Arc<SandboxHub>>,
}

impl CatalogDirectory {
    /// A directory over `fixed` drivers and the catalog.
    #[must_use]
    pub fn new(fixed: Vec<Arc<dyn AgentDriver>>, catalog: Arc<CatalogService>) -> Self {
        Self { fixed: FixedDirectory::new(fixed), catalog, sandbox: None }
    }

    /// The same directory, with sessions able to run in containers.
    #[must_use]
    pub fn with_sandbox(mut self, sandbox: Arc<SandboxHub>) -> Self {
        self.sandbox = Some(sandbox);
        self
    }
}

impl AgentDirectory for CatalogDirectory {
    fn list(&self) -> Vec<AgentInfo> {
        let mut infos = self.fixed.list();
        let taken: HashSet<AgentId> = infos.iter().map(|info| info.id.clone()).collect();
        infos.extend(self.catalog.infos().into_iter().filter(|info| !taken.contains(&info.id)));
        infos
    }

    fn prepare<'a>(
        &'a self,
        id: &'a AgentId,
        cwd: &'a Path,
        sandbox: Option<bool>,
    ) -> BoxFuture<'a, Result<PreparedAgent, DirectoryError>> {
        if self.fixed.find(id).is_some() {
            return self.fixed.prepare(id, cwd, sandbox);
        }
        Box::pin(async move {
            let (info, launch) = self.catalog.prepare_launch(id).await?;
            let client_fs = launch.client_fs;
            let program = launch.command.program.clone();
            let config = AcpAgentConfig { info, command: launch.command };
            // Sandbox decision, in priority order:
            // - an explicit per-session `true`, or `sandbox.mode=on`: required — a broken endpoint answers the
            //   create request with the error instead of silently running on the host;
            // - no explicit choice and the default on (`DIRIGENT_SANDBOX_DEFAULT`): attempt a container; when
            //   no usable endpoint exists the session still starts, but on the host and marked as a fallback
            //   the session manager warns about loudly and records in the session;
            // - an explicit `false`, or the documented `DIRIGENT_SANDBOX_DEFAULT=0` opt-out: host, no fallback.
            let required = sandbox == Some(true)
                || (sandbox.is_none() && self.sandbox.as_ref().is_some_and(|hub| hub.enabled()));
            let default_attempt = sandbox.is_none()
                && !required
                && self.sandbox.as_ref().is_some_and(|hub| hub.default_wanted());
            let (driver, sandbox_fallback): (Arc<dyn AgentDriver>, Option<String>) = match &self.sandbox {
                Some(hub) if required || default_attempt => {
                    match hub.runtime_for_agent(id, Some(Path::new(&program))) {
                        Ok(runtime) => (
                            Arc::new(
                                AcpDriver::with_attach(config, Arc::new(SandboxAttach { runtime }))
                                    .with_client_fs(client_fs),
                            ),
                            None,
                        ),
                        Err(err) if required => {
                            return Err(DirectoryError::Unavailable(err.to_string()));
                        }
                        Err(err) => (
                            Arc::new(AcpDriver::new(config).with_client_fs(client_fs)),
                            Some(err.to_string()),
                        ),
                    }
                }
                None if sandbox == Some(true) => {
                    return Err(DirectoryError::Unavailable("sandboxing is not available here".to_owned()));
                }
                _ => (Arc::new(AcpDriver::new(config).with_client_fs(client_fs)), None),
            };
            let mut start = StartSession::new(cwd);
            start.sandbox = sandbox;
            Ok(PreparedAgent { driver, start, eager: true, sandbox_fallback })
        })
    }

    fn driver(&self, id: &AgentId) -> Option<Arc<dyn AgentDriver>> {
        self.fixed.driver(id).or_else(|| self.catalog.driver_for(id, None).ok())
    }

    fn driver_for(&self, id: &AgentId, sandbox: Option<bool>) -> Option<Arc<dyn AgentDriver>> {
        if let Some(driver) = self.fixed.driver(id) {
            return Some(driver);
        }
        // The attach parameter is the sandbox choice the stored session was created with: wanted means
        // the agent runs in the workspace's container again — and when no container can be provided the
        // answer is no driver at all, never a plain host process under a sandboxed session's name.
        let attach = match &self.sandbox {
            Some(hub) if hub.wanted(sandbox) => {
                let runtime = hub.runtime().ok()?;
                Some(Arc::new(SandboxAttach { runtime }) as Arc<dyn dirigent_drivers::acp::Attach>)
            }
            None if sandbox == Some(true) => return None,
            _ => None,
        };
        self.catalog.driver_for(id, attach).ok()
    }

    fn fixed_drivers(&self) -> Vec<Arc<dyn AgentDriver>> {
        self.fixed.fixed_drivers()
    }
}
