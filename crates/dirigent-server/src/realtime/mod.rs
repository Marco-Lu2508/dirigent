//! The realtime companion relay (P5 PFM5): runtime state, the provider seam and the live session.
//!
//! The route is in `routes/voice_realtime.rs`. The relay loop is in [`relay`], the buffers and the provider pump in
//! [`live`], the tool host in [`host`]. The provider is a trait object: production wires none yet (no vendor wire
//! protocol is built, so the route answers `409 not_configured`); tests wire `dirigent_voice::realtime::fake`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use dirigent_forge::clock::{Clock, SystemClock};
use dirigent_voice::realtime::RealtimeProvider;

pub(crate) mod host;
pub(crate) mod live;
pub(crate) mod relay;

/// What the server holds for the relay: the provider, the clock and the set of browser sessions that have a relay.
///
/// `Default` is what the binary uses: no provider (the route answers `409 not_configured`) and the system clock. A
/// vendor implementation is wired with [`RealtimeRuntime::set_provider`]; tests wire the fake provider and a manual
/// clock the same way, before they open a socket.
pub struct RealtimeRuntime {
    provider: RwLock<Option<Arc<dyn RealtimeProvider>>>,
    clock: RwLock<Arc<dyn Clock>>,
    active: Arc<Mutex<HashSet<String>>>,
}

impl Default for RealtimeRuntime {
    fn default() -> Self {
        Self {
            provider: RwLock::new(None),
            clock: RwLock::new(SystemClock::shared()),
            active: Arc::new(Mutex::new(HashSet::new())),
        }
    }
}

impl RealtimeRuntime {
    /// Wires the provider connector.
    pub fn set_provider(&self, provider: Arc<dyn RealtimeProvider>) {
        *self.provider.write().unwrap_or_else(PoisonError::into_inner) = Some(provider);
    }

    /// Replaces the clock of the idle and maximum limits (a test seam).
    pub fn set_clock(&self, clock: Arc<dyn Clock>) {
        *self.clock.write().unwrap_or_else(PoisonError::into_inner) = clock;
    }

    /// The provider connector, if one is wired.
    #[must_use]
    pub fn provider(&self) -> Option<Arc<dyn RealtimeProvider>> {
        self.provider.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The clock of the limits.
    #[must_use]
    pub fn clock(&self) -> Arc<dyn Clock> {
        Arc::clone(&self.clock.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Number of relays that are open now.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.active.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Takes the one relay slot of a browser session; `None` when it already has a relay.
    #[must_use]
    pub fn try_acquire(&self, session: &str) -> Option<ActiveSlot> {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active
            .insert(session.to_owned())
            .then(|| ActiveSlot { set: Arc::clone(&self.active), session: session.to_owned() })
    }
}

/// The relay slot of one browser session. Dropping it, when the relay ends or the upgrade fails, frees the slot.
pub struct ActiveSlot {
    set: Arc<Mutex<HashSet<String>>>,
    session: String,
}

impl Drop for ActiveSlot {
    fn drop(&mut self) {
        self.set.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.session);
    }
}
