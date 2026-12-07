//! A scripted provider for tests and for local development without a vendor. It never opens a socket: the test pushes
//! the events the provider "sends" and reads back what the relay delivered.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use async_trait::async_trait;
use serde_json::Value;
use tokio::sync::mpsc;

use super::relay::{ProviderEvent, ProviderLink, ProviderRx, ProviderTx, RealtimeProvider};
use super::session::SessionParams;
use crate::error::VoiceError;
use crate::remote::ApiKey;

/// What the fake saw.
#[derive(Debug, Default)]
struct Seen {
    key: Option<String>,
    params: Option<SessionParams>,
    audio: Vec<Vec<u8>>,
    results: Vec<(String, Value)>,
    connects: u32,
    closed: bool,
}

/// Locks the record; a poisoned lock still holds a usable record.
fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The provider side of the seam. Accepts one connection.
pub struct FakeProvider {
    seen: Arc<Mutex<Seen>>,
    events: Mutex<Option<mpsc::UnboundedReceiver<ProviderEvent>>>,
}

/// The test's view of the fake.
#[derive(Clone)]
pub struct FakeHandle {
    seen: Arc<Mutex<Seen>>,
    events: mpsc::UnboundedSender<ProviderEvent>,
}

impl FakeProvider {
    /// A fake and the handle that scripts it.
    #[must_use]
    pub fn new() -> (Self, FakeHandle) {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let provider = Self { seen: Arc::clone(&seen), events: Mutex::new(Some(events_rx)) };
        (provider, FakeHandle { seen, events: events_tx })
    }
}

impl FakeHandle {
    /// Makes the provider send `event`.
    pub fn push(&self, event: ProviderEvent) {
        let _ = self.events.send(event);
    }

    /// The key the relay attached when it connected. Only a test reads it: the browser never gets it.
    #[must_use]
    pub fn key_seen(&self) -> Option<String> {
        lock(&self.seen).key.clone()
    }

    /// The model and voice of the connection.
    #[must_use]
    pub fn params_seen(&self) -> Option<SessionParams> {
        lock(&self.seen).params.clone()
    }

    /// The audio frames the relay delivered, in order.
    #[must_use]
    pub fn audio_received(&self) -> Vec<Vec<u8>> {
        lock(&self.seen).audio.clone()
    }

    /// The tool results the relay delivered, in order.
    #[must_use]
    pub fn results_received(&self) -> Vec<(String, Value)> {
        lock(&self.seen).results.clone()
    }

    /// How many times the relay connected.
    #[must_use]
    pub fn connects(&self) -> u32 {
        lock(&self.seen).connects
    }

    /// True once the relay closed its side.
    #[must_use]
    pub fn closed(&self) -> bool {
        lock(&self.seen).closed
    }
}

#[async_trait]
impl RealtimeProvider for FakeProvider {
    async fn connect(&self, params: &SessionParams, key: &ApiKey) -> Result<ProviderLink, VoiceError> {
        {
            let mut seen = lock(&self.seen);
            seen.connects += 1;
            seen.key = Some(key.expose().to_owned());
            seen.params = Some(params.clone());
        }
        let rx =
            self.events.lock().unwrap_or_else(PoisonError::into_inner).take().ok_or(VoiceError::Transport)?;
        Ok(ProviderLink {
            tx: Box::new(FakeTx { seen: Arc::clone(&self.seen) }),
            rx: Box::new(FakeRx { rx, ended: false }),
        })
    }
}

struct FakeTx {
    seen: Arc<Mutex<Seen>>,
}

#[async_trait]
impl ProviderTx for FakeTx {
    async fn send_audio(&mut self, pcm: Vec<u8>) -> Result<(), VoiceError> {
        lock(&self.seen).audio.push(pcm);
        Ok(())
    }

    async fn send_tool_result(&mut self, call_id: &str, output: Value) -> Result<(), VoiceError> {
        lock(&self.seen).results.push((call_id.to_owned(), output));
        Ok(())
    }

    async fn close(&mut self) {
        lock(&self.seen).closed = true;
    }
}

struct FakeRx {
    rx: mpsc::UnboundedReceiver<ProviderEvent>,
    ended: bool,
}

#[async_trait]
impl ProviderRx for FakeRx {
    async fn next(&mut self) -> Option<ProviderEvent> {
        if self.ended {
            return None;
        }
        let event = self.rx.recv().await;
        if matches!(event, None | Some(ProviderEvent::Closed)) {
            self.ended = true;
        }
        event
    }
}
