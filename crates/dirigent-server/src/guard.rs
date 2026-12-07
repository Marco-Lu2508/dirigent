//! Request guard for `/api/v1`: session cookie, Origin and CSRF checks, and `last_seen` maintenance.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::{CSRF_HEADER, SESSION_COOKIE, routes};
use dirigent_store::AuthSession;

use crate::app::AppState;
use crate::auth::{constant_time_eq, sha256_hex};
use crate::error::HttpError;
use crate::sessions::{blocking, now_ms};

/// `last_seen` is written at most this often, in milliseconds.
const TOUCH_INTERVAL_MS: i64 = 60_000;

/// Value of the session cookie in the request, if present.
#[must_use]
pub fn cookie_value(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|line| line.split(';'))
        .map(str::trim)
        .find_map(|pair| pair.strip_prefix(SESSION_COOKIE)?.strip_prefix('=').map(str::to_owned))
        .filter(|value| !value.is_empty())
}

/// Whether an `Origin` header matches the `Host` header. Compares the authority part only, so the scheme is ignored.
#[must_use]
pub fn origin_matches_host(origin: &str, host: &str) -> bool {
    let authority = origin.split_once("://").map_or(origin, |(_, rest)| rest);
    let authority = authority.split('/').next().unwrap_or_default();
    !host.is_empty() && constant_time_eq(authority, host)
}

/// Checks the Origin header, if present, against the Host header.
fn check_origin(headers: &HeaderMap) -> Result<(), HttpError> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let origin = origin.to_str().unwrap_or_default();
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    if origin_matches_host(origin, host) {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::Forbidden, "origin not allowed"))
    }
}

/// Checks the CSRF header against the session's token, in constant time.
fn check_csrf(headers: &HeaderMap, session: &AuthSession) -> Result<(), HttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &session.csrf_token) {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::Forbidden, "missing or invalid CSRF token"))
    }
}

/// Whether a request with this method may change state, so it must carry the CSRF token: everything except the safe
/// methods of RFC 9110 (`GET`, `HEAD`, `OPTIONS`, `TRACE`). A `PUT`, `PATCH` or `DELETE` is as dangerous as a `POST`.
fn changes_state(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE)
}

/// Middleware for every `/api/v1` route except pairing.
///
/// Order: cookie (401), Origin (403), CSRF on every state-changing method (403). `bootstrap` is exempt from CSRF
/// because it is the call that hands the token out, and it changes no state.
pub async fn require_session(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let Some(raw) = cookie_value(req.headers()) else {
        return HttpError::new(ErrorCode::Unauthorized, "not paired").into_response();
    };
    let digest = sha256_hex(&raw);
    let now = now_ms();
    let store = state.store.clone();
    let lookup = digest.clone();
    let session = match blocking(move || store.get_auth_session(&lookup, now)).await {
        Ok(Some(session)) => session,
        Ok(None) => {
            return HttpError::new(ErrorCode::Unauthorized, "session expired or unknown").into_response();
        }
        Err(err) => return err.into_response(),
    };
    if let Err(err) = check_origin(req.headers()) {
        return err.into_response();
    }
    let is_bootstrap = req.uri().path() == routes::BOOTSTRAP;
    if changes_state(req.method()) && !is_bootstrap && check_csrf(req.headers(), &session).is_err() {
        return HttpError::new(ErrorCode::Forbidden, "missing or invalid CSRF token").into_response();
    }
    if now.saturating_sub(session.last_seen_ms) >= TOUCH_INTERVAL_MS {
        let store = state.store.clone();
        if let Err(err) = blocking(move || store.touch_auth_session(&digest, now)).await {
            return err.into_response();
        }
    }
    req.extensions_mut().insert(session);
    next.run(req).await
}

/// Status returned for a rejected request; kept as a function so tests and handlers agree on it.
#[must_use]
pub fn rejection_status(code: ErrorCode) -> StatusCode {
    crate::error::status_for(code)
}
