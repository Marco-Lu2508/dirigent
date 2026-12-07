//! Per-agent capability probes of the capabilities routes (P4 PB16).
//!
//! Every configured agent has one [`InventoryCache`]: over a [`CapabilityProbe`] where the agent has a listing command,
//! over [`NoListing`] where it has none (its inventory is empty, never an error). The source is injected as an
//! [`InventorySource`], so tests answer from fixtures and never run an agent binary.

use std::collections::BTreeMap;
use std::sync::Arc;

use dirigent_drivers::capabilities::{CapabilityError, InventoryCache, InventorySource};
use dirigent_types::Capability;
use futures::future::BoxFuture;

/// The source of an agent without a listing command: it answers an empty list.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoListing;

impl InventorySource for NoListing {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Capability>, CapabilityError>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// One snapshot cache per configured agent id.
#[derive(Default)]
pub struct CapabilityRegistry {
    caches: BTreeMap<String, Arc<InventoryCache>>,
}

impl CapabilityRegistry {
    /// Registers `agent` over `source`. A later entry for the same id replaces the earlier one.
    pub fn insert(&mut self, agent: impl Into<String>, source: Arc<dyn InventorySource>) {
        let agent = agent.into();
        let cache = Arc::new(InventoryCache::new(agent.clone(), source));
        self.caches.insert(agent, cache);
    }

    /// Registers `agent` with [`NoListing`] unless it already has an entry.
    pub fn insert_default(&mut self, agent: impl Into<String>) {
        let agent = agent.into();
        if !self.caches.contains_key(&agent) {
            self.insert(agent, Arc::new(NoListing));
        }
    }

    /// The cache of `agent`, when it is configured.
    #[must_use]
    pub fn get(&self, agent: &str) -> Option<&Arc<InventoryCache>> {
        self.caches.get(agent)
    }
}
