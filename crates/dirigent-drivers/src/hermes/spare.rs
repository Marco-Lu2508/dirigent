//! The warm spare: one initialised viewer per (profile, working directory, environment), started in the background so
//! that the next session with the same key pays only for what is left of the handshake.
//!
//! A viewer runs `session/new` for its working directory while it starts, so a spare cannot serve a session in another
//! directory; the key keeps that honest. A spare is replaced after use and ended when the driver is dropped.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use dirigent_acp::{AcpError, AcpEvent, AcpSession, AcpSessionConfig};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// An initialised viewer and its event stream.
pub(super) type Started = (AcpSession, mpsc::Receiver<AcpEvent>);

/// What makes a spare usable for a session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SpareKey {
    /// Hermes profile (`-p`).
    pub profile: String,
    /// Working directory of the session.
    pub cwd: PathBuf,
    /// Extra environment of the session.
    pub env: Vec<(String, String)>,
}

/// The spares of one driver.
#[derive(Default)]
pub(super) struct Spares {
    enabled: bool,
    slots: Mutex<HashMap<SpareKey, JoinHandle<Result<Started, AcpError>>>>,
}

impl Spares {
    /// Spares are kept only when `enabled` (`warm_spare = true`).
    pub(super) fn new(enabled: bool) -> Self {
        Self { enabled, slots: Mutex::new(HashMap::new()) }
    }

    /// Takes the spare for `key`, waiting for it if it is still starting. A spare whose viewer has died or whose
    /// start failed is dropped and reported as absent, so the caller starts a fresh viewer.
    pub(super) async fn take(&self, key: &SpareKey) -> Option<Started> {
        let handle = self.slots.lock().ok()?.remove(key)?;
        match handle.await {
            Ok(Ok((session, mut events))) => match events.try_recv() {
                Ok(AcpEvent::Exited { .. }) | Err(mpsc::error::TryRecvError::Disconnected) => {
                    tracing::debug!(profile = %key.profile, "warm spare had exited, starting a fresh viewer");
                    None
                }
                // Anything else a spare says before its first session is dropped with it; none is expected.
                Ok(AcpEvent::Update(_)) | Err(mpsc::error::TryRecvError::Empty) => Some((session, events)),
            },
            Ok(Err(error)) => {
                tracing::debug!(profile = %key.profile, %error, "warm spare failed to start");
                None
            }
            Err(_) => None,
        }
    }

    /// Starts a spare for `key` in the background unless one exists already or spares are off.
    pub(super) fn refill(&self, key: SpareKey, config: AcpSessionConfig) {
        if !self.enabled {
            return;
        }
        let Ok(mut slots) = self.slots.lock() else { return };
        if slots.contains_key(&key) {
            return;
        }
        slots.insert(key, tokio::spawn(AcpSession::start(config)));
    }
}

impl Drop for Spares {
    fn drop(&mut self) {
        // A viewer still starting is aborted; a finished one is dropped with its handle, which kills the process.
        if let Ok(slots) = self.slots.get_mut() {
            for (_, handle) in slots.drain() {
                handle.abort();
            }
        }
    }
}
