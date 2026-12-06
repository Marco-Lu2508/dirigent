//! A CDP session: requests routed to one attached target, and that target's events only (P4 PB1).

use serde_json::Value;
use tokio::sync::broadcast;

use super::client::CdpClient;
use super::frames::CdpEvent;
use crate::error::BrowserError;

/// A handle on one attached target of a [`CdpClient`].
#[derive(Clone)]
pub struct SessionHandle {
    client: CdpClient,
    id: String,
}

impl SessionHandle {
    /// Binds `client` to the session `id` the browser returned when it attached the target.
    #[must_use]
    pub fn new(client: CdpClient, id: impl Into<String>) -> Self {
        Self { client, id: id.into() }
    }

    /// The session id this handle routes to.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Sends a request on this session. Same errors as [`CdpClient::send`].
    ///
    /// # Errors
    ///
    /// See [`CdpClient::send`].
    pub async fn send(&self, method: &str, params: Value) -> Result<Value, BrowserError> {
        self.client.send(method, params, Some(&self.id)).await
    }

    /// Receives the events of this session only.
    #[must_use]
    pub fn subscribe(&self) -> SessionEvents {
        SessionEvents { rx: self.client.subscribe(), id: self.id.clone() }
    }
}

/// The events of one session, in the order the browser sent them.
pub struct SessionEvents {
    rx: broadcast::Receiver<CdpEvent>,
    id: String,
}

impl SessionEvents {
    /// Waits for the next event of this session. Returns `None` once the connection is gone.
    /// Events of other sessions are skipped, and so are events lost to a lagging receiver.
    pub async fn recv(&mut self) -> Option<CdpEvent> {
        loop {
            match self.rx.recv().await {
                Ok(event) if event.session_id.as_deref() == Some(self.id.as_str()) => return Some(event),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}
