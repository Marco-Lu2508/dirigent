//! The `tracing` layer that feeds the log ring. Each event is redacted before it is stored, and only warnings and
//! errors are published on the hub, so the hub stays quiet for the entries the UI polls.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use dirigent_redact::SecretSet;
use dirigent_types::{GlobalEvent, LogEvent, LogLevel};
use tracing::Subscriber;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

use super::{FileSink, LogRing, event_to_entry};
use crate::hub::EventHub;

/// The exact secret values that log text is redacted against.
pub type SecretsSlot = Arc<Mutex<SecretSet>>;

/// The hub that warnings and errors are published on. It is filled once the server state exists. Events logged before
/// that are stored in the ring but not published.
pub type HubSlot = Arc<OnceLock<Arc<EventHub>>>;

/// A `tracing` layer that stores each event in a [`LogRing`] after redaction.
#[derive(Debug)]
pub struct LogLayer {
    ring: Arc<LogRing>,
    hub: HubSlot,
    secrets: SecretsSlot,
    file: Option<Arc<FileSink>>,
}

impl LogLayer {
    /// Creates the layer over `ring`. It publishes warnings and errors through `hub` and redacts against `secrets`.
    #[must_use]
    pub fn new(ring: Arc<LogRing>, hub: HubSlot, secrets: SecretsSlot) -> Self {
        Self { ring, hub, secrets, file: None }
    }

    /// Also writes every redacted entry to `file`.
    #[must_use]
    pub fn with_file(mut self, file: Arc<FileSink>) -> Self {
        self.file = Some(file);
        self
    }
}

impl<S: Subscriber> Layer<S> for LogLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let now_ms = now_ms();
        let entry = {
            let secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
            self.ring.push_with(|seq| event_to_entry(event, seq, now_ms, &secrets))
        };
        if let Some(file) = &self.file {
            file.write(&entry);
        }
        if entry.level <= LogLevel::Warn
            && let Some(hub) = self.hub.get()
        {
            hub.publish_global(GlobalEvent::Logs(LogEvent::Appended(entry)));
        }
    }
}

/// Milliseconds since the Unix epoch, or 0 when the clock is before it.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
