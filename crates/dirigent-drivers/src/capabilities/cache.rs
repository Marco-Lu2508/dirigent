//! The 60 s snapshot cache with an injected clock.

use std::sync::Arc;
use std::time::Duration;

use dirigent_types::{Capability, CapabilityInventory};
use futures::future::BoxFuture;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::Mutex;

use super::CapabilityError;

/// How long a snapshot stays fresh.
pub const CACHE_TTL: Duration = Duration::from_secs(60);

/// Where an inventory comes from: a probe process or the metadata of an ACP session.
pub trait InventorySource: Send + Sync {
    /// Reads the inventory now. Never returns a partial list.
    fn list(&self) -> BoxFuture<'_, Result<Vec<Capability>, CapabilityError>>;
}

/// A source of the current time, injected so tests do not wait for the cache to expire.
pub trait Clock: Send + Sync {
    /// The current time.
    fn now(&self) -> OffsetDateTime;
}

/// The wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

/// The newest successful snapshot of one agent. Failures are never cached, so a failing agent is probed again by the
/// next call.
pub struct InventoryCache {
    agent: String,
    source: Arc<dyn InventorySource>,
    clock: Arc<dyn Clock>,
    ttl: Duration,
    slot: Mutex<Option<(OffsetDateTime, CapabilityInventory)>>,
}

impl std::fmt::Debug for InventoryCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InventoryCache").field("agent", &self.agent).finish_non_exhaustive()
    }
}

impl InventoryCache {
    /// A cache for `agent` over `source`, on the wall clock with the 60 s lifetime.
    #[must_use]
    pub fn new(agent: impl Into<String>, source: Arc<dyn InventorySource>) -> Self {
        Self::with_clock(agent, source, Arc::new(SystemClock))
    }

    /// Like [`InventoryCache::new`] with another clock.
    #[must_use]
    pub fn with_clock(
        agent: impl Into<String>,
        source: Arc<dyn InventorySource>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self { agent: agent.into(), source, clock, ttl: CACHE_TTL, slot: Mutex::new(None) }
    }

    /// The snapshot, probing only when there is none or it is 60 s old. Concurrent callers share one probe.
    pub async fn get(&self) -> Result<CapabilityInventory, CapabilityError> {
        let mut slot = self.slot.lock().await;
        let now = self.clock.now();
        if let Some((taken, inventory)) = slot.as_ref() {
            // A clock that went backwards counts as expired.
            let age = now - *taken;
            if age >= time::Duration::ZERO && age < self.ttl {
                return Ok(inventory.clone());
            }
        }
        self.fill(&mut slot, now).await
    }

    /// Forces a new probe; the snapshot is replaced only when it succeeds.
    pub async fn refresh(&self) -> Result<CapabilityInventory, CapabilityError> {
        let mut slot = self.slot.lock().await;
        let now = self.clock.now();
        self.fill(&mut slot, now).await
    }

    /// Drops the snapshot; the next [`InventoryCache::get`] probes.
    pub async fn invalidate(&self) {
        *self.slot.lock().await = None;
    }

    async fn fill(
        &self,
        slot: &mut Option<(OffsetDateTime, CapabilityInventory)>,
        now: OffsetDateTime,
    ) -> Result<CapabilityInventory, CapabilityError> {
        let items = self.source.list().await?;
        let captured_at = now.format(&Rfc3339).map_err(|e| CapabilityError::Spawn(e.to_string()))?;
        let inventory = CapabilityInventory { agent: self.agent.clone(), captured_at, items };
        *slot = Some((now, inventory.clone()));
        Ok(inventory)
    }
}
