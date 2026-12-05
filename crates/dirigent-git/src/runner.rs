//! The git runner: one per server, holding the configuration and the process limit.
//!
//! Process code (argument hardening, timeouts, output caps) arrives with the runner task; this
//! shell only fixes the type and its policy handling.

use std::sync::{Arc, RwLock};

use tokio::sync::Semaphore;

use crate::config::GitConfig;

/// Runs git with the settings of one [`GitConfig`]. Share it through the returned `Arc`.
#[derive(Debug)]
pub struct GitRunner {
    /// Settings given to [`GitRunner::new`]; `run_hooks` and `trust_foreign_owner` are read from `policy`.
    cfg: GitConfig,
    /// Live `(run_hooks, trust_foreign_owner)`, replaced by [`GitRunner::set_policy`].
    /// Read by the process code of the runner task; unused in this shell.
    #[allow(dead_code)]
    policy: RwLock<(bool, bool)>,
    /// Bounds the number of git processes running at the same time.
    #[allow(dead_code)]
    slots: Semaphore,
}

impl GitRunner {
    /// Creates a runner for `cfg`. At least one process slot is always available.
    #[must_use]
    pub fn new(cfg: GitConfig) -> Arc<GitRunner> {
        let slots = Semaphore::new(cfg.max_concurrent.max(1));
        let policy = RwLock::new((cfg.run_hooks, cfg.trust_foreign_owner));
        Arc::new(GitRunner { cfg, policy, slots })
    }

    /// The settings the runner was created with.
    #[must_use]
    pub fn config(&self) -> &GitConfig {
        &self.cfg
    }

    /// Replaces the hook and owner policy for calls started afterwards; running calls keep the old one.
    pub fn set_policy(&self, run_hooks: bool, trust_foreign_owner: bool) {
        // A poisoned lock still holds the last written pair of plain booleans, so it is safe to overwrite.
        let mut guard = match self.policy.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *guard = (run_hooks, trust_foreign_owner);
    }
}
