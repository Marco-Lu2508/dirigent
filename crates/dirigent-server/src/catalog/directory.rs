//! The agent directory: what sessions ask to find and start an agent. It merges the drivers that are configured
//! one by one (Prime, Hermes, the agents file's own drivers) with the catalog's entries.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use dirigent_drivers::{AgentDriver, StartSession};
use dirigent_protocol::api::ErrorCode;
use dirigent_types::{AgentId, AgentInfo};
use futures::future::BoxFuture;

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
}

/// Finds agents and prepares them for a session.
pub trait AgentDirectory: Send + Sync {
    /// Every agent, with `available` from the last health check.
    fn list(&self) -> Vec<AgentInfo>;

    /// Resolves how to start `id` in `cwd`. `sandbox` is the request's override; this directory has no sandbox yet
    /// (CAT-15) and ignores it.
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
        _sandbox: Option<bool>,
    ) -> BoxFuture<'a, Result<PreparedAgent, DirectoryError>> {
        Box::pin(async move {
            let driver = self.find(id).ok_or_else(|| DirectoryError::NotFound(id.clone()))?;
            if !driver.info().available {
                return Err(DirectoryError::Unavailable("agent is not available".to_owned()));
            }
            Ok(PreparedAgent { driver: Arc::clone(driver), start: StartSession::new(cwd) })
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
}

impl CatalogDirectory {
    /// A directory over `fixed` drivers and the catalog.
    #[must_use]
    pub fn new(fixed: Vec<Arc<dyn AgentDriver>>, catalog: Arc<CatalogService>) -> Self {
        Self { fixed: FixedDirectory::new(fixed), catalog }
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
            let driver = self.catalog.prepare_driver(id).await?;
            Ok(PreparedAgent { driver, start: StartSession::new(cwd) })
        })
    }

    fn driver(&self, id: &AgentId) -> Option<Arc<dyn AgentDriver>> {
        self.fixed.driver(id).or_else(|| self.catalog.driver_for(id).ok())
    }

    fn fixed_drivers(&self) -> Vec<Arc<dyn AgentDriver>> {
        self.fixed.fixed_drivers()
    }
}
