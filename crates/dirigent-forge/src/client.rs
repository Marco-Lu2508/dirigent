//! HTTP client of the forge adapters (D4, D5): one pinned address, redirects off, token buckets, bounded retries and
//! status mapping. The `Authorization` header is built only here and is never logged.
//!
//! Two lanes share the pinned connection. The user lane takes tokens from the user bucket. The poll lane (PI12) takes
//! tokens from a second bucket with a hard hourly cap, never retries inside a tick, and answers `304` as
//! [`Conditional::NotModified`]. Time comes from an injected [`Clock`].

use std::sync::Arc;
use std::time::Duration;

use dirigent_types::{ForgeConfig, ForgeId, ForgeKind};
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, IF_MODIFIED_SINCE, IF_NONE_MATCH,
    RETRY_AFTER,
};
use reqwest::redirect::Policy;
use reqwest::{Method, Response};
use tracing::Instrument;
use url::{Host, Url};

use crate::base_url::Resolved;
use crate::bucket::{Bucket, DEFAULT_BURST, DEFAULT_RATE_PER_SEC};
use crate::clock::{Clock, SystemClock};
use crate::conditional::{Conditional, Validators};
use crate::error::ForgeError;
use crate::token::ForgeToken;

/// Poll requests allowed in any one hour to one forge (PI12). The bucket holds [`POLL_BURST`] tokens and refills at
/// `POLL_BUDGET_PER_HOUR - POLL_BURST` per hour, so no hour can hold more than this many poll requests.
pub const POLL_BUDGET_PER_HOUR: u32 = 120;
/// Burst of the poll bucket: the requests of one tick that may go out at once.
pub const POLL_BURST: u32 = 2;

/// The poll budget bucket of one forge: the hourly budget minus the burst is refilled per hour, the burst starts full.
#[must_use]
pub fn new_poll_bucket(clock: Arc<dyn Clock>) -> Bucket {
    let refill = f64::from(POLL_BUDGET_PER_HOUR - POLL_BURST) / 3600.0;
    Bucket::with_clock(refill, POLL_BURST, clock)
}

/// Time allowed for the connection to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Time allowed for one request, including its body.
const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest rate-limit wait the client takes itself. A longer wait is returned as [`ForgeError::RateLimited`].
const MAX_RATE_WAIT_SECS: u64 = 60;
/// Rate-limit retries after the first attempt (user lane only).
const MAX_RATE_RETRIES: u32 = 2;
/// Delay before the single retry of a 5xx answer (user lane only).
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

/// Which bucket a request is paid from, and which retry rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// The user's own calls: the user bucket, bounded retries.
    User,
    /// Polls: the poll bucket, no retry inside the tick.
    Poll,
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
    poll_bucket: Bucket,
    clock: Arc<dyn Clock>,
}

impl ForgeClient {
    /// Builds the client for one forge on the system clock. See [`ForgeClient::new_with_clock`].
    ///
    /// # Errors
    /// [`ForgeError::Transport`] when the HTTP client cannot be built.
    pub fn new(cfg: ForgeConfig, token: Option<ForgeToken>, resolved: Resolved) -> Result<Self, ForgeError> {
        Self::new_with_clock(cfg, token, resolved, SystemClock::shared())
    }

    /// Builds the client for one forge from its configuration, its optional token, the validated base URL and the clock
    /// its buckets and retries use.
    ///
    /// The host is pinned to `resolved.addr` with `resolve`, so the request never looks the name up again. Redirects
    /// are not followed, and proxies from the environment are not used, because a proxy would bypass the pin.
    ///
    /// # Errors
    /// [`ForgeError::Transport`] when the HTTP client cannot be built.
    pub fn new_with_clock(
        cfg: ForgeConfig,
        token: Option<ForgeToken>,
        resolved: Resolved,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, ForgeError> {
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
            bucket: Bucket::with_clock(DEFAULT_RATE_PER_SEC, DEFAULT_BURST, Arc::clone(&clock)),
            poll_bucket: new_poll_bucket(Arc::clone(&clock)),
            clock,
        })
    }

    /// Replaces the poll bucket. The server keeps one poll budget per forge, so a client rebuilt for a new tick keeps
    /// counting against the same hourly budget.
    #[must_use]
    pub fn with_poll_bucket(mut self, bucket: Bucket) -> Self {
        self.poll_bucket = bucket;
        self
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

    /// The clock of this client, shared with the poll loop that owns it.
    #[must_use]
    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    /// How long the next poll request would wait for the poll bucket right now. Zero when a poll may go out now. The
    /// poll loop skips a poll whose wait is longer than the poll interval.
    pub async fn poll_wait_hint(&self) -> Duration {
        self.poll_bucket.wait_hint().await
    }

    /// Sends one request through the user bucket, with the token and the retry rules, and returns the successful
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
        let payload = encode_body(body)?;
        match self.dispatch(method, endpoint, url, payload, Lane::User, None).await? {
            Some(response) => Ok(response),
            // Without validators the forge has no reason to answer 304; treat it as an unexpected status.
            None => Err(ForgeError::Unexpected { status: 304 }),
        }
    }

    /// A poll GET (PI12): paid from the poll bucket, sent with the stored validators (`If-None-Match`,
    /// `If-Modified-Since`). A `304` is [`Conditional::NotModified`] and its body is not read. A fresh answer returns its
    /// body and the validators to store for the next poll. There is no retry inside the call: a rate limit comes back as
    /// [`ForgeError::RateLimited`] with the forge's wait, and the poll loop sleeps for it.
    ///
    /// # Errors
    /// As [`ForgeClient::send`], with no in-tick retry; [`ForgeError::Malformed`] when the body is too large.
    pub async fn send_conditional(
        &self,
        endpoint: Endpoint,
        url: Url,
        validators: Option<&Validators>,
    ) -> Result<Conditional, ForgeError> {
        match self.dispatch(Method::GET, endpoint, url, None, Lane::Poll, validators).await? {
            None => Ok(Conditional::NotModified),
            Some(response) => {
                let validators = Validators::from_headers(response.headers());
                let body = read_body(response).await?;
                Ok(Conditional::Fresh { body, validators })
            }
        }
    }

    /// Checks the origin and the body, then runs the request with its span. `None` is a `304` answer to a conditional
    /// request.
    async fn dispatch(
        &self,
        method: Method,
        endpoint: Endpoint,
        url: Url,
        body: Option<Vec<u8>>,
        lane: Lane,
        validators: Option<&Validators>,
    ) -> Result<Option<Response>, ForgeError> {
        if !same_origin(&self.base, &url) {
            return Err(ForgeError::Malformed { field: "url" });
        }
        let span = tracing::info_span!(
            "forge_request",
            forge = %self.forge.as_str(),
            endpoint = endpoint.name(),
        );
        self.run(method, url, body, lane, validators).instrument(span).await
    }

    /// The retry loop of the lane. The user lane takes at most two waits of up to 60 seconds for rate limits and one
    /// 1-second retry for a 5xx answer; the poll lane takes no retry.
    async fn run(
        &self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        lane: Lane,
        validators: Option<&Validators>,
    ) -> Result<Option<Response>, ForgeError> {
        let mut rate_retries = 0;
        let mut server_retried = false;
        loop {
            self.bucket_for(lane).take().await;
            let response = self.attempt(method.clone(), url.clone(), body.clone(), validators).await?;
            let status = response.status().as_u16();
            tracing::info!(status, "forge answered");
            if status == 304 && validators.is_some() {
                return Ok(None);
            }
            if response.status().is_success() {
                return Ok(Some(response));
            }
            let wait = wait_secs(response.headers(), self.clock.as_ref());
            if lane == Lane::Poll {
                return Err(ForgeError::from_response(status, wait, ""));
            }
            match (status, wait) {
                (429 | 403, Some(secs)) => {
                    if secs > MAX_RATE_WAIT_SECS || rate_retries >= MAX_RATE_RETRIES {
                        return Err(ForgeError::RateLimited { retry_after_secs: Some(secs) });
                    }
                    rate_retries += 1;
                    self.clock.sleep(Duration::from_secs(secs)).await;
                }
                (429, None) => {
                    return Err(ForgeError::RateLimited { retry_after_secs: None });
                }
                (500..=599, _) if !server_retried => {
                    server_retried = true;
                    self.clock.sleep(SERVER_ERROR_DELAY).await;
                }
                // The body of a failed answer is dropped here, never stored (see ForgeError::from_response).
                _ => return Err(ForgeError::from_response(status, None, "")),
            }
        }
    }

    /// The bucket that pays for a request of the lane.
    fn bucket_for(&self, lane: Lane) -> &Bucket {
        match lane {
            Lane::User => &self.bucket,
            Lane::Poll => &self.poll_bucket,
        }
    }

    /// One request on the wire. The `Authorization` header is marked sensitive and built only in this function.
    async fn attempt(
        &self,
        method: Method,
        url: Url,
        body: Option<Vec<u8>>,
        validators: Option<&Validators>,
    ) -> Result<Response, ForgeError> {
        let mut request = self.http.request(method, url);
        if let Some(token) = &self.token {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
                .map_err(|_| ForgeError::Malformed { field: "token" })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        if let Some(validators) = validators {
            if let Some(etag) = validators.etag.as_deref().and_then(|v| HeaderValue::from_str(v).ok()) {
                request = request.header(IF_NONE_MATCH, etag);
            }
            if let Some(since) =
                validators.last_modified.as_deref().and_then(|v| HeaderValue::from_str(v).ok())
            {
                request = request.header(IF_MODIFIED_SINCE, since);
            }
        }
        if let Some(bytes) = body {
            request = request.header(CONTENT_TYPE, HeaderValue::from_static("application/json")).body(bytes);
        }
        request.send().await.map_err(|_| ForgeError::Transport)
    }
}

/// Serializes an optional JSON body and checks its size.
fn encode_body(body: Option<serde_json::Value>) -> Result<Option<Vec<u8>>, ForgeError> {
    let Some(value) = body else { return Ok(None) };
    let bytes = serde_json::to_vec(&value).map_err(|_| ForgeError::Malformed { field: "body" })?;
    if bytes.len() > MAX_REQUEST_BODY_BYTES {
        return Err(ForgeError::Malformed { field: "body" });
    }
    Ok(Some(bytes))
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
/// minus the clock's current Unix time. `None` when neither header is present or readable.
fn wait_secs(headers: &HeaderMap, clock: &dyn Clock) -> Option<u64> {
    if let Some(value) = headers.get(RETRY_AFTER) {
        return value.to_str().ok()?.trim().parse().ok();
    }
    let reset: u64 = headers.get(RATE_RESET_HEADER)?.to_str().ok()?.trim().parse().ok()?;
    Some(reset.saturating_sub(clock.unix_secs()))
}
