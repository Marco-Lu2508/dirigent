//! Routes of the browser service (P4 PB6): open a tab, run an action in it, close it, take it over. Each handler checks
//! the CSRF token and the paired session, then acts for the browser session of that client (see `guard`). Errors carry
//! a stable code and a message with no path, no URL and no command line.

use std::sync::Arc;

use axum::extract::{Extension, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use dirigent_browser::{BrowserError, BrowserService};
use dirigent_protocol::api::{OpenTabRequest, OpenTabResponse, TakeoverRequest};
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::{ActionResult, BrowserAction, TabId};
use serde::Serialize;
use url::Url;

use super::guard::{browser_session, check_csrf};
use crate::app::AppState;

/// Number of leading characters of the token hash written to audit rows: enough to tell clients apart, never the token.
const CLIENT_PREFIX_CHARS: usize = 12;

/// An error on the wire: an HTTP status, a stable machine code and a message that is safe to show.
#[derive(Debug, Serialize)]
pub struct BrowserHttpError {
    /// Stable machine-readable category, such as `blocked_url`.
    code: &'static str,
    /// Text the UI can show.
    message: String,
    /// The HTTP status; not part of the body.
    #[serde(skip)]
    status: StatusCode,
}

impl BrowserHttpError {
    /// Builds an error with a status, a code and a message.
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), status }
    }
}

impl IntoResponse for BrowserHttpError {
    fn into_response(self) -> Response {
        let status = self.status;
        (status, Json(self)).into_response()
    }
}

/// Maps a [`BrowserError`] to its status and code. Errors with no client meaning become a generic 500 and one audit
/// row that names only the kind of failure.
pub(super) fn from_browser(err: BrowserError) -> BrowserHttpError {
    match err {
        BrowserError::AnnotationLimit => BrowserHttpError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "annotation_limit",
            "annotation limit reached",
        ),
        BrowserError::BlockedUrl(reason) => {
            BrowserHttpError::new(StatusCode::FORBIDDEN, "blocked_url", format!("URL refused: {reason}"))
        }
        BrowserError::UnknownTab(_) => {
            BrowserHttpError::new(StatusCode::NOT_FOUND, "unknown_tab", "unknown tab")
        }
        BrowserError::TabLimit => {
            BrowserHttpError::new(StatusCode::TOO_MANY_REQUESTS, "tab_limit", "tab limit reached")
        }
        BrowserError::Timeout => BrowserHttpError::new(
            StatusCode::GATEWAY_TIMEOUT,
            "timeout",
            "the browser did not answer in time",
        ),
        BrowserError::Invalid(text) => BrowserHttpError::new(StatusCode::BAD_REQUEST, "invalid", text),
        other => {
            let kind = match other {
                BrowserError::Cdp(_) => "cdp",
                BrowserError::ChromiumMissing => "chromium_missing",
                BrowserError::Launch(_) => "launch",
                _ => "other",
            };
            tracing::error!(target: "audit", op = "browser.error", kind, "browser operation failed");
            BrowserHttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "browser_error", "browser error")
        }
    }
}

/// The browser service, or 503 `browser_unavailable` when Chromium is missing and the service was never started.
fn require_browser(state: &AppState) -> Result<Arc<BrowserService>, BrowserHttpError> {
    state.browser.clone().ok_or_else(|| {
        BrowserHttpError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "browser_unavailable",
            "browser is not available",
        )
    })
}

/// CSRF check, then the service. Every browser handler starts here.
pub(super) fn gate(
    state: &AppState,
    auth: &AuthSession,
    headers: &HeaderMap,
) -> Result<Arc<BrowserService>, BrowserHttpError> {
    check_csrf(headers, auth)?;
    require_browser(state)
}

/// The audit-row form of a client: a prefix of its token hash.
fn client_prefix(auth: &AuthSession) -> String {
    auth.token_hash.chars().take(CLIENT_PREFIX_CHARS).collect()
}

/// `POST browser/tabs`: opens a tab for the paired client. One `browser.tab.open` audit row per success.
async fn open_tab(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(body): Json<OpenTabRequest>,
) -> Result<Json<OpenTabResponse>, BrowserHttpError> {
    let browser = gate(&state, &auth, &headers)?;
    let url = Url::parse(&body.url)
        .map_err(|_| BrowserHttpError::new(StatusCode::BAD_REQUEST, "invalid", "URL does not parse"))?;
    let tab = browser.open_tab(browser_session(&auth), &url).await.map_err(from_browser)?;
    tracing::info!(target: "audit", op = "browser.tab.open", client = %client_prefix(&auth), tab = %tab.0, "browser tab opened");
    Ok(Json(OpenTabResponse { tab }))
}

/// `POST browser/tabs/{tab}/action`: runs one action in a tab the paired client owns.
async fn act(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(tab): Path<String>,
    Json(action): Json<BrowserAction>,
) -> Result<Json<ActionResult>, BrowserHttpError> {
    let browser = gate(&state, &auth, &headers)?;
    let result = browser.act(&browser_session(&auth), &TabId(tab), action).await.map_err(from_browser)?;
    Ok(Json(result))
}

/// `POST browser/tabs/{tab}/close`. Closing one tab is not in the service yet, so the route answers 501 after its
/// checks instead of closing every tab of the client.
async fn close_tab(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Path(_tab): Path<String>,
) -> Response {
    match gate(&state, &auth, &headers) {
        Ok(_) => BrowserHttpError::new(
            StatusCode::NOT_IMPLEMENTED,
            "not_implemented",
            "closing one tab is not available yet",
        )
        .into_response(),
        Err(err) => err.into_response(),
    }
}

/// `POST browser/takeover`. The takeover state is not in the service yet, so the route answers 501 after its checks.
async fn takeover(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    Json(_body): Json<TakeoverRequest>,
) -> Response {
    match gate(&state, &auth, &headers) {
        Ok(_) => BrowserHttpError::new(
            StatusCode::NOT_IMPLEMENTED,
            "not_implemented",
            "takeover is not available yet",
        )
        .into_response(),
        Err(err) => err.into_response(),
    }
}

/// The browser routes. Merged into the guarded router by `routes::browser`.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::BROWSER_TABS, post(open_tab))
        .route(routes::BROWSER_TAB_ACTION, post(act))
        .route(routes::BROWSER_TAB_CLOSE, post(close_tab))
        .route(routes::BROWSER_TAKEOVER, post(takeover))
        .merge(super::annotations::router())
}
