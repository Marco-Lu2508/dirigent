//! Native HTTP client for the routes Desktop and the dashboard use on the gateway listener (reference §3.3).
//!
//! Every request carries its own single-use `native-http` ticket in `x-hermes-gateway-ticket`, never an `Origin`
//! header, and `?profile=`. A 401 or 403 is retried once with a new ticket. The gateway listens on loopback (a remote
//! gateway is reached through an SSH forward), so plain HTTP is enough and no TLS backend is needed; only loopback
//! addresses are accepted so a ticket can never leave the machine. Ticket values never reach logs or errors.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::BoxFuture;
use reqwest::header::{CONTENT_TYPE, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url, redirect};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::HermesError;
use crate::ticket::Ticket;
use crate::tickets::{TicketPurpose, TicketSource};

const TICKET_HEADER: &str = "x-hermes-gateway-ticket";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Largest HTTP body accepted from the gateway.
const MAX_BODY: usize = 16 << 20;
/// Longest error text of Hermes that is passed on.
const MAX_DETAIL: usize = 400;

/// Where tickets come from. [`TicketSource`] is the production implementation; tests may supply their own.
pub trait TicketProvider: Send + Sync + 'static {
    /// Mints one single-use ticket. The value is secret: callers must not log it.
    fn mint_ticket<'a>(
        &'a self,
        purpose: TicketPurpose,
        profile: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Ticket, HermesError>>;
}

impl TicketProvider for TicketSource {
    fn mint_ticket<'a>(
        &'a self,
        purpose: TicketPurpose,
        profile: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Ticket, HermesError>> {
        Box::pin(self.mint(purpose, profile))
    }
}

/// HTTP client of one gateway listener.
pub struct NativeHttp {
    client: Client,
    base: Url,
    tickets: Arc<dyn TicketProvider>,
    unreachable: Option<Arc<AtomicBool>>,
}

impl std::fmt::Debug for NativeHttp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeHttp").field("base", &self.base.as_str()).finish_non_exhaustive()
    }
}

impl NativeHttp {
    /// A client for the listener at `base_url` (`http://127.0.0.1:<port>`); tickets come from `tickets`.
    pub fn new(base_url: &str, tickets: Arc<dyn TicketProvider>) -> Result<Self, HermesError> {
        let base = Url::parse(base_url)
            .ok()
            .filter(|url| url.scheme() == "http" && url.host_str().is_some_and(is_loopback))
            .ok_or_else(|| {
                HermesError::Protocol("the gateway HTTP address is not a loopback http:// URL".into())
            })?;
        let client = Client::builder()
            .no_proxy()
            .redirect(redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|error| HermesError::Protocol(format!("could not build the HTTP client: {error}")))?;
        Ok(Self { client, base, tickets, unreachable: None })
    }

    /// Sets `flag` whenever a request cannot connect or no ticket can be minted, so its owner knows that the gateway
    /// may have moved or exited.
    #[must_use]
    pub fn with_unreachable_flag(mut self, flag: Arc<AtomicBool>) -> Self {
        self.unreachable = Some(flag);
        self
    }

    /// `GET path?profile=<profile>` with a fresh ticket.
    pub async fn get<R: DeserializeOwned>(&self, path: &str, profile: &str) -> Result<R, HermesError> {
        self.execute(Method::GET, path, profile, None).await
    }

    /// Sends `body` as JSON with `method` (`PUT`, `POST`, `DELETE`, ...). An empty answer decodes as `null`, so
    /// `R = ()` and `R = Option<_>` work for routes without a body. A status of 400 or above becomes
    /// [`HermesError::Protocol`] carrying Hermes' own `detail` text.
    pub async fn send<B: Serialize, R: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        profile: &str,
        body: &B,
    ) -> Result<R, HermesError> {
        let body = serde_json::to_vec(body)
            .map_err(|error| HermesError::Protocol(format!("could not encode the request body: {error}")))?;
        self.execute(method, path, profile, Some(body)).await
    }

    async fn execute<R: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        profile: &str,
        body: Option<Vec<u8>>,
    ) -> Result<R, HermesError> {
        let url = self.url(path, profile)?;
        let mut refused = StatusCode::UNAUTHORIZED;
        for attempt in 1..=2_u8 {
            let (status, bytes) = self.attempt(&method, &url, profile, body.as_deref()).await?;
            if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                tracing::debug!(
                    attempt,
                    status = status.as_u16(),
                    "the gateway refused a native HTTP ticket"
                );
                refused = status;
                continue;
            }
            #[cfg(feature = "test-seams")]
            crate::exchange_tap::note(
                "http",
                method.as_str(),
                &serde_json::json!({
                    "path": path,
                    "body": body.as_deref().and_then(|b| serde_json::from_slice::<Value>(b).ok()),
                }),
                &serde_json::json!({
                    "status": status.as_u16(),
                    "body": serde_json::from_slice::<Value>(&bytes).ok(),
                }),
            );
            return decode(status, &bytes);
        }
        Err(HermesError::Ticket(format!(
            "the gateway refused the native-http ticket twice (HTTP {})",
            refused.as_u16()
        )))
    }

    /// One request with its own ticket. Returns the status and the (size-capped) body.
    async fn attempt(
        &self,
        method: &Method,
        url: &Url,
        profile: &str,
        body: Option<&[u8]>,
    ) -> Result<(StatusCode, Vec<u8>), HermesError> {
        let ticket = match self.tickets.mint_ticket(TicketPurpose::NativeHttp, Some(profile)).await {
            Ok(ticket) => ticket,
            Err(error) => {
                self.mark_stale();
                return Err(error);
            }
        };
        let mut value = HeaderValue::from_str(ticket.expose())
            .map_err(|_| HermesError::Ticket("the gateway ticket is not a valid header value".into()))?;
        value.set_sensitive(true);
        let mut request = self.client.request(method.clone(), url.clone()).header(TICKET_HEADER, value);
        if let Some(body) = body {
            request = request.header(CONTENT_TYPE, "application/json").body(body.to_vec());
        }
        let mut response = request.send().await.map_err(|error| self.transport_error(&error))?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| self.transport_error(&error))? {
            if bytes.len() + chunk.len() > MAX_BODY {
                return Err(HermesError::Protocol("the HTTP body from Hermes is too large".into()));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok((status, bytes))
    }

    /// `path` (with an optional query) on this listener plus `profile`; anything that would leave it is refused.
    fn url(&self, path: &str, profile: &str) -> Result<Url, HermesError> {
        let mut url = self.base.join(path).ok().filter(|url| {
            url.scheme() == self.base.scheme()
                && url.host_str() == self.base.host_str()
                && url.port() == self.base.port()
        });
        if let Some(url) = &mut url
            && !profile.is_empty()
        {
            url.query_pairs_mut().append_pair("profile", profile);
        }
        url.ok_or_else(|| HermesError::Protocol("the request path does not stay on the gateway".into()))
    }

    /// Tells the owner that the gateway may have moved or exited.
    fn mark_stale(&self) {
        if let Some(flag) = &self.unreachable {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// Maps a failed request to an error that does not repeat the URL, and notes an unreachable gateway.
    fn transport_error(&self, error: &reqwest::Error) -> HermesError {
        use std::io::{Error, ErrorKind};
        if error.is_connect() {
            self.mark_stale();
        }
        let (kind, what) = if error.is_timeout() {
            (ErrorKind::TimedOut, "timed out")
        } else if error.is_connect() {
            (ErrorKind::ConnectionRefused, "could not connect")
        } else {
            (ErrorKind::Other, "failed")
        };
        HermesError::Io(Error::new(kind, format!("the Hermes gateway HTTP request {what}")))
    }
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Decodes a success body, or turns an error status into a message with Hermes' own text.
fn decode<R: DeserializeOwned>(status: StatusCode, bytes: &[u8]) -> Result<R, HermesError> {
    if !status.is_success() {
        return Err(HermesError::Protocol(format!(
            "Hermes answered HTTP {}: {}",
            status.as_u16(),
            detail(bytes)
        )));
    }
    let bytes = if bytes.iter().all(u8::is_ascii_whitespace) { b"null" } else { bytes };
    serde_json::from_slice(bytes)
        .map_err(|error| HermesError::Protocol(format!("Hermes sent an unexpected HTTP body: {error}")))
}

/// The `detail` of a `FastAPI` error body (a string, or a list of validation messages), else a generic text.
fn detail(bytes: &[u8]) -> String {
    let text = match serde_json::from_slice::<Value>(bytes).ok().and_then(|body| match body {
        Value::Object(mut map) => {
            map.remove("detail").or_else(|| map.remove("error")).or_else(|| map.remove("message"))
        }
        _ => None,
    }) {
        Some(Value::String(text)) => text,
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.get("msg").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("; "),
        _ => String::new(),
    };
    let text = if text.is_empty() { "no further detail".to_owned() } else { text };
    text.chars().take(MAX_DETAIL).collect()
}
