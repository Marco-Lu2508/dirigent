//! Push sender: the trait the notifier calls, and the HTTP implementation over the workspace `reqwest` client.
//!
//! The HTTP sender pins the connection to the addresses that [`super::ssrf::resolve_checked`] approved, sends no
//! redirects, bounds every timeout, and reads only the status line of the push service's answer (no body is read).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures::future::BoxFuture;

use super::crypto::{encrypt, vapid_authorization};
use super::ssrf::{Resolver, resolve_checked};
use super::vapid::VapidKeys;
use super::{PushError, Subscription};

/// How long a push may stay queued at the push service, in seconds.
const TTL_SECS: u32 = 3600;
/// VAPID JWT lifetime, in seconds (RFC 8292 allows up to 24 hours).
const JWT_LIFETIME_SECS: i64 = 12 * 3600;

/// Sends one encrypted payload to one subscription.
pub trait PushSender: Send + Sync {
    /// Sends `payload` (plaintext JSON) to `sub`.
    ///
    /// # Errors
    ///
    /// [`PushError`] for an encryption, transport or non-2xx failure.
    fn send<'a>(&'a self, sub: &'a Subscription, payload: &'a [u8]) -> BoxFuture<'a, Result<(), PushError>>;
}

/// The Web Push sender over the workspace HTTP client.
#[derive(Clone)]
pub struct HttpPushSender {
    vapid: VapidKeys,
    resolver: Arc<dyn Resolver>,
}

impl HttpPushSender {
    /// A sender that signs with `vapid` and resolves endpoints through `resolver`.
    #[must_use]
    pub fn new(vapid: VapidKeys, resolver: Arc<dyn Resolver>) -> Self {
        Self { vapid, resolver }
    }

    async fn deliver(&self, sub: &Subscription, payload: &[u8]) -> Result<(), PushError> {
        let (url, addrs) = resolve_checked(&sub.endpoint, self.resolver.as_ref())
            .map_err(|e| PushError::Transport(e.to_string()))?;
        let host =
            url.host_str().ok_or_else(|| PushError::Transport("endpoint has no host".to_owned()))?.to_owned();
        let ua_public =
            URL_SAFE_NO_PAD.decode(&sub.p256dh).map_err(|e| PushError::Encryption(e.to_string()))?;
        let auth = URL_SAFE_NO_PAD.decode(&sub.auth).map_err(|e| PushError::Encryption(e.to_string()))?;
        let body = encrypt(&ua_public, &auth, payload)?;
        let audience = format!("{}://{}", url.scheme(), host);
        let exp = now_unix() + JWT_LIFETIME_SECS;
        let authorization =
            vapid_authorization(self.vapid.private(), self.vapid.public_key(), &audience, exp)?;
        let status = post(&url, &host, &addrs, &authorization, body).await?;
        if (200..300).contains(&status) { Ok(()) } else { Err(PushError::Status(status)) }
    }
}

impl PushSender for HttpPushSender {
    fn send<'a>(&'a self, sub: &'a Subscription, payload: &'a [u8]) -> BoxFuture<'a, Result<(), PushError>> {
        Box::pin(self.deliver(sub, payload))
    }
}

/// POSTs `body` to `url`, connected only to `addrs`. Returns the status code.
async fn post(
    url: &url::Url,
    host: &str,
    addrs: &[SocketAddr],
    authorization: &str,
    body: Vec<u8>,
) -> Result<u16, PushError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(5))
        .resolve_to_addrs(host, addrs)
        .build()
        .map_err(|e| PushError::Transport(e.to_string()))?;
    let response = client
        .post(url.as_str())
        .header("TTL", TTL_SECS.to_string())
        .header("Urgency", "normal")
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("Authorization", authorization)
        .body(body)
        .send()
        .await
        .map_err(|e| PushError::Transport(e.to_string()))?;
    Ok(response.status().as_u16())
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
