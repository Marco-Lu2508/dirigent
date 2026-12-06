//! HTTP client of the forge adapters (D4, D5): one pinned address, redirects off, a token bucket, bounded retries and
//! status mapping. The `Authorization` header is built only here and is never logged.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dirigent_types::{ForgeConfig, ForgeId, ForgeKind};
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{Method, Response};
use tracing::Instrument;
use url::{Host, Url};

use crate::base_url::Resolved;
use crate::bucket::{Bucket, DEFAULT_BURST, DEFAULT_RATE_PER_SEC};
use crate::error::ForgeError;
use crate::token::ForgeToken;

/// Time allowed for the connection to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Time allowed for one request, including its body.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest rate-limit wait the client takes itself. A longer wait is returned as [`ForgeError::RateLimited`].
const MAX_RATE_WAIT_SECS: u64 = 60;
/// Rate-limit retries after the first attempt.
const MAX_RATE_RETRIES: u32 = 2;
/// Delay before the single retry of a 5xx answer.
const SERVER_ERROR_DELAY: Duration = Duration::from_secs(1);
/// Largest response body the client reads.
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
/// Largest JSON request body the client sends. A larger body is refused before any connection is made.
pub const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;
/// Header of GitHub-style rate limit reset: a Unix time in seconds.
const RATE_RESET_HEADER: &str = "x-ratelimit-reset";

/// Adapter endpoints. Each adapter builds the path of its endpoint; no path comes from user input (D4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    /// List the issues of a repository.
    ListIssues,
    /// List the pull requests of a repository.
    ListPulls,
    /// Fetch one issue.
    GetIssue,
    /// Fetch one pull request.
    GetPull,
    /// List the check runs of a pull request.
    ListChecks,
    /// Merge a pull request (user action).
    MergePull,
    /// Post a comment (user action).
    CreateComment,
}

impl Endpoint {
    /// Stable name for tracing spans. It never contains user input.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ListIssues => "list_issues",
            Self::ListPulls => "list_pulls",
            Self::GetIssue => "get_issue",
            Self::GetPull => "get_pull",
            Self::ListChecks => "list_checks",
            Self::MergePull => "merge_pull",
            Self::CreateComment => "create_comment",
        }
    }
}

/// HTTP client of one forge. The address of the base URL is pinned to the one the validator approved.
pub struct ForgeClient {
    http: reqwest::Client,
    base: Url,
    forge: ForgeId,
    kind: ForgeKind,
    max_pages: u32,
    token: Option<ForgeToken>,
    bucket: Bucket,
}

impl ForgeClient {
    /// Builds the client for one forge from its configuration, its optional token and the validated base URL.
    ///
    /// The host is pinned to `resolved.addr` with `resolve`, so the request never looks the name up again. Redirects
    /// are not followed, and proxies from the environment are not used, because a proxy would bypass the pin.
    ///
    /// # Errors
    /// [`ForgeError::Transport`] when the HTTP client cannot be built.
    pub fn new(cfg: ForgeConfig, token: Option<ForgeToken>, resolved: Resolved) -> Result<Self, ForgeError> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        let mut builder = reqwest::Client::builder()
            .default_headers(headers)
            .user_agent(concat!("dirigent/", env!("CARGO_PKG_VERSION")))
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(TOTAL_TIMEOUT);
        if let Some(Host::Domain(domain)) = resolved.url.host() {
            builder = builder.resolve(domain, resolved.addr);
        }
        let http = builder.build().map_err(|_| ForgeError::Transport)?;
        Ok(Self {
            http,
            base: resolved.url,
            forge: cfg.id,
            kind: cfg.kind,
            max_pages: cfg.max_pages,
            token,
            bucket: Bucket::new(DEFAULT_RATE_PER_SEC, DEFAULT_BURST),
        })
    }

    /// The identifier of the forge, the only name that goes into tracing spans.
    #[must_use]
    pub fn forge_id(&self) -> &ForgeId {
        &self.forge
    }

    /// The kind of the forge.
    #[must_use]
    pub const fn kind(&self) -> ForgeKind {
        self.kind
    }

    /// The configured page limit of list calls.
    #[must_use]
    pub const fn max_pages(&self) -> u32 {
        self.max_pages
    }

    /// The validated base URL. Requests may only go to its origin.
    #[must_use]
    pub fn base_url(&self) -> &Url {
        &self.base
    }

    /// Sends one request through the token bucket, with the token and the retry rules, and returns the successful
    /// response. The response body is still unread.
    ///
    /// # Errors
    /// [`ForgeError::Malformed`] when `url` is not on the base URL's origin; [`ForgeError::RateLimited`] when the forge
    /// asks for a wait over 60 seconds or the retries ran out; the mapped status otherwise; [`ForgeError::Transport`]
    /// when the connection fails.
    pub async fn send(&self, method: Method, endpoint: Endpoint, url: Url) -> Result<Response, ForgeError> {
        self.send_json(method, endpoint, url, None).await
    }

    /// Like [`ForgeClient::send`], with an optional JSON request body. The body is serialized once and re-sent
    /// unchanged on every retry; `Content-Type: application/json` is set only when a body is present.
    ///
    /// # Errors
    /// [`ForgeError::Malformed`] when `url` is not on the base URL's origin, or when the body cannot be serialized or
    /// is larger than [`MAX_REQUEST_BODY_BYTES`] (refused before any connection); otherwise as [`ForgeClient::send`].
    pub async fn send_json(
        &self,
        method: Method,
        endpoint: Endpoint,
        url: Url,
        body: Option<serde_json::Value>,
    ) -> Result<Response, ForgeError> {
        if !same_origin(&self.base, &url) {
            return Err(ForgeError::Malformed { field: "url" });
        }
        let payload = match body {
            None => None,
            Some(value) => {
                let bytes =
                    serde_json::to_vec(&value).map_err(|_| ForgeError::Malformed { field: "body" })?;
                if bytes.len() > MAX_REQUEST_BODY_BYTES {
                    return Err(ForgeError::Malformed { field: "body" });
                }
                Some(bytes)
            }
        };
        let span = tracing::info_span!(
            "forge_request",
            forge = %self.forge.as_str(),
            endpoint = endpoint.name(),
        );
        self.send_with_retry(method, url, payload).instrument(span).await
    }

    /// The retry loop: at most two waits of up to 60 seconds for rate limits, one 1-second retry for a 5xx answer.
    async fn send_with_retry(
        &self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
    ) -> Result<Response, ForgeError> {
        let mut rate_retries = 0;
        let mut server_retried = false;
        loop {
            self.bucket.take().await;
            let response = self.attempt(method.clone(), url.clone(), body.clone()).await?;
            let status = response.status().as_u16();
            tracing::info!(status, "forge answered");
            if response.status().is_success() {
                return Ok(response);
            }
            let wait = wait_secs(response.headers());
            match (status, wait) {
                (429 | 403, Some(secs)) => {
                    if secs > MAX_RATE_WAIT_SECS || rate_retries >= MAX_RATE_RETRIES {
                        return Err(ForgeError::RateLimited { retry_after_secs: Some(secs) });
                    }
                    rate_retries += 1;
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                }
                (429, None) => {
                    return Err(ForgeError::RateLimited { retry_after_secs: None });
                }
                (500..=599, _) if !server_retried => {
                    server_retried = true;
                    tokio::time::sleep(SERVER_ERROR_DELAY).await;
                }
                // The body of a failed answer is dropped here, never stored (see ForgeError::from_response).
                _ => return Err(ForgeError::from_response(status, None, "")),
            }
        }
    }

    /// One request on the wire. The `Authorization` header is marked sensitive and built only in this function.
    async fn attempt(&self, method: Method, url: Url, body: Option<Vec<u8>>) -> Result<Response, ForgeError> {
        let mut request = self.http.request(method, url);
        if let Some(token) = &self.token {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
                .map_err(|_| ForgeError::Malformed { field: "token" })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(bytes) = body {
            request = request.header(CONTENT_TYPE, HeaderValue::from_static("application/json")).body(bytes);
        }
        request.send().await.map_err(|_| ForgeError::Transport)
    }
}

/// True when both URLs have the same scheme, host and port. Paths are not compared.
#[must_use]
pub fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

/// Reads a response body up to [`MAX_BODY_BYTES`]. A larger body is a malformed answer.
///
/// # Errors
/// [`ForgeError::Malformed`] when the body is too large; [`ForgeError::Transport`] when reading fails.
pub async fn read_body(mut response: Response) -> Result<Vec<u8>, ForgeError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| ForgeError::Transport)? {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(ForgeError::Malformed { field: "body" });
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Seconds to wait from the rate-limit headers: `Retry-After` in seconds, else `X-RateLimit-Reset` (a Unix time)
/// minus the current time. `None` when neither header is present or readable.
fn wait_secs(headers: &HeaderMap) -> Option<u64> {
    if let Some(value) = headers.get(RETRY_AFTER) {
        return value.to_str().ok()?.trim().parse().ok();
    }
    let reset: u64 = headers.get(RATE_RESET_HEADER)?.to_str().ok()?.trim().parse().ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Some(reset.saturating_sub(now))
}
