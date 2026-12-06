//! Session guard of the browser routes (P4 PB6). The browser session of a request is the paired client that sent it:
//! a tab belongs to the client that opened it, and no other client can act on it or read its frames.

use axum::http::{HeaderMap, StatusCode};
use dirigent_protocol::CSRF_HEADER;
use dirigent_store::AuthSession;
use dirigent_types::SessionId;

use super::routes::BrowserHttpError;
use crate::auth::constant_time_eq;

/// The browser session of the paired client. Derived from the stored token hash, so the key is stable for one
/// pairing and never holds the cookie value.
#[must_use]
pub fn browser_session(auth: &AuthSession) -> SessionId {
    SessionId::new(format!("browser:{}", auth.token_hash))
}

/// Checks the CSRF header against the paired session's token, in constant time. The `/api/v1` guard already checks
/// it for every POST; the browser routes check it again so that each state change states its own requirement.
pub fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), BrowserHttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(BrowserHttpError::new(StatusCode::FORBIDDEN, "forbidden", "missing or invalid CSRF token"))
    }
}
