//! Web Push notifier: subscriptions, VAPID keys and the fan-out of turn-end and needs-input events.
//!
//! The server hook calls [`Notifier::on_event`] on a spawned task, so a slow push service never holds a session.
//! Sends go through the [`PushSender`] trait; the real one is [`HttpPushSender`], tests use a recording sender.
//! With no subscriptions, `on_event` returns before it reads anything (D10: no cost for users who never enabled it).

pub mod crypto;
pub mod sender;
pub mod ssrf;
mod store;
mod vapid;

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;

pub use sender::{HttpPushSender, PushSender};
pub use ssrf::{Resolver, SystemResolver};
pub use store::SubscriptionStore;
pub use vapid::{VapidKeys, ensure_vapid};

use crate::SchedError;

/// Largest payload sent to a push service, in bytes (the body is encrypted, so this bounds the plaintext).
pub const MAX_PAYLOAD: usize = 4096;

/// A stored push subscription. `p256dh` and `auth` are the browser's public key and auth secret, base64url.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subscription {
    /// Identifier of the row.
    pub id: String,
    /// The push service endpoint, unique in the store.
    pub endpoint: String,
    /// The browser's P-256 public key, base64url (uncompressed point).
    pub p256dh: String,
    /// The browser's 16-byte auth secret, base64url.
    pub auth: String,
    /// Creation time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
}

/// A failed push. `Status` carries the HTTP status of the push service's answer.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PushError {
    /// The payload is larger than [`MAX_PAYLOAD`].
    #[error("push payload exceeds 4 KiB")]
    PayloadTooLarge,
    /// The message could not be encrypted (bad subscriber key or a failed random source).
    #[error("push encryption failed: {0}")]
    Encryption(String),
    /// The request could not be built or sent, or the endpoint failed the address checks.
    #[error("push transport failed: {0}")]
    Transport(String),
    /// The push service answered with a status other than 2xx.
    #[error("push service answered HTTP {0}")]
    Status(u16),
}

/// What the server reports to the notifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyEvent {
    /// A turn of the session ended.
    TurnEnd {
        /// The session that finished its turn.
        session_id: String,
        /// The session's display title.
        title: String,
    },
    /// The session waits for the user (a question or a permission).
    NeedsInput {
        /// The session that waits.
        session_id: String,
        /// The session's display title.
        title: String,
    },
}

/// The JSON body sent to the browser. It holds only the title, a fixed short text and the session id.
#[derive(Debug, Serialize, PartialEq, Eq)]
struct Body<'a> {
    title: &'a str,
    #[serde(rename = "body")]
    text: &'a str,
    session: &'a str,
}

/// Fan-out of events to every stored subscription.
#[derive(Clone)]
pub struct Notifier {
    inner: Arc<Inner>,
}

struct Inner {
    store: SubscriptionStore,
    vapid: VapidKeys,
    sender: Arc<dyn PushSender>,
    resolver: Arc<dyn Resolver>,
}

impl Notifier {
    /// Opens the subscription store on the database at `db` (applying migrations) and the VAPID keys in `data_dir`.
    ///
    /// # Errors
    ///
    /// Fails if the database or the secret store cannot be opened, or the VAPID key cannot be created.
    pub fn open(db: &Path, data_dir: &Path, resolver: Arc<dyn Resolver>) -> Result<Self, SchedError> {
        let store = SubscriptionStore::open(db)?;
        let secrets = dirigent_store::SecretStore::open(data_dir, None)
            .map_err(|e| SchedError::Io(format!("secret store: {e}")))?;
        let vapid = ensure_vapid(&secrets)?;
        let sender = Arc::new(HttpPushSender::new(vapid.clone(), Arc::clone(&resolver)));
        Ok(Self::with_parts(store, vapid, sender, resolver))
    }

    /// Builds a notifier from explicit parts. Tests use this with a recording sender.
    #[must_use]
    pub fn with_parts(
        store: SubscriptionStore,
        vapid: VapidKeys,
        sender: Arc<dyn PushSender>,
        resolver: Arc<dyn Resolver>,
    ) -> Self {
        Self { inner: Arc::new(Inner { store, vapid, sender, resolver }) }
    }

    /// The VAPID public key the browser subscribes with (base64url, uncompressed point).
    #[must_use]
    pub fn public_key(&self) -> &str {
        self.inner.vapid.public_key()
    }

    /// Stores a subscription after the endpoint passes the address checks. Re-subscribing an endpoint updates its keys.
    ///
    /// # Errors
    ///
    /// [`SchedError::UnsafeEndpoint`] if the endpoint is not https or its host is not public; store errors otherwise.
    pub async fn add_subscription(
        &self,
        endpoint: &str,
        p256dh: &str,
        auth: &str,
    ) -> Result<Subscription, SchedError> {
        ssrf::resolve_checked(endpoint, self.inner.resolver.as_ref())?;
        self.inner.store.insert(endpoint, p256dh, auth).await
    }

    /// Removes the subscription with `id`. Returns whether a row was removed.
    ///
    /// # Errors
    ///
    /// Store errors.
    pub async fn remove_subscription(&self, id: &str) -> Result<bool, SchedError> {
        self.inner.store.delete(id).await
    }

    /// Lists every stored subscription.
    ///
    /// # Errors
    ///
    /// Store errors.
    pub async fn subscriptions(&self) -> Result<Vec<Subscription>, SchedError> {
        self.inner.store.list().await
    }

    /// Sends `payload` to every subscription, each on its own task. A 404 or 410 answer deletes that subscription.
    /// One failing subscription does not stop the others. Returns the number of subscriptions that accepted.
    ///
    /// # Errors
    ///
    /// [`PushError::PayloadTooLarge`] before any send if the payload is over [`MAX_PAYLOAD`].
    pub async fn broadcast(&self, payload: &[u8]) -> Result<usize, PushError> {
        if payload.len() > MAX_PAYLOAD {
            return Err(PushError::PayloadTooLarge);
        }
        let subs = self.inner.store.list().await.map_err(|e| PushError::Transport(e.to_string()))?;
        let mut tasks = tokio::task::JoinSet::new();
        for sub in subs {
            let inner = Arc::clone(&self.inner);
            let payload = payload.to_vec();
            tasks.spawn(async move {
                match inner.sender.send(&sub, &payload).await {
                    Ok(()) => true,
                    Err(PushError::Status(404 | 410)) => {
                        let _ = inner.store.delete(&sub.id).await;
                        false
                    }
                    Err(_) => false,
                }
            });
        }
        let mut accepted = 0;
        while let Some(joined) = tasks.join_next().await {
            if matches!(joined, Ok(true)) {
                accepted += 1;
            }
        }
        Ok(accepted)
    }

    /// Fans one event out to every subscription. Returns at once when there are none.
    pub async fn on_event(&self, event: &NotifyEvent) {
        let Ok(subs) = self.inner.store.list().await else { return };
        if subs.is_empty() {
            return;
        }
        let Ok(payload) = payload_for(event) else { return };
        let _ = self.broadcast(&payload).await;
    }
}

/// The JSON payload of one event: `{title, body, session}` with a fixed body text per variant.
///
/// # Errors
///
/// [`PushError::PayloadTooLarge`] if the title makes the JSON exceed [`MAX_PAYLOAD`].
pub fn payload_for(event: &NotifyEvent) -> Result<Vec<u8>, PushError> {
    let (title, body, session) = match event {
        NotifyEvent::TurnEnd { session_id, title } => (title.as_str(), "Turn finished", session_id.as_str()),
        NotifyEvent::NeedsInput { session_id, title } => {
            (title.as_str(), "Waiting for your answer", session_id.as_str())
        }
    };
    let json = serde_json::to_vec(&Body { title, text: body, session })
        .map_err(|e| PushError::Encryption(e.to_string()))?;
    if json.len() > MAX_PAYLOAD {
        return Err(PushError::PayloadTooLarge);
    }
    Ok(json)
}
