//! HTTP support of the orchestration routes (CO7): the error type with its stable codes, who the caller is, and the
//! idempotency wrapper every mutating route runs through.
//!
//! Caller rule: every route sits behind `guard::require_session` (cookie, Origin, CSRF). On top of that every mutating
//! handler checks the CSRF header again ([`caller`]), so a handler stays safe if it is ever mounted elsewhere. The
//! caller is [`Actor::User`] unless the request names an agent session in [`AGENT_SESSION_HEADER`]; such a request is
//! [`Actor::Session`] and is refused by every user-only route. The header can only lower the caller's rights.

use std::future::Future;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use dirigent_protocol::CSRF_HEADER;
use dirigent_sched::error::{DelegationError, OrchError};
use dirigent_store::AuthSession;
use dirigent_types::{Actor, SessionId, UserId};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::app::AppState;
use crate::auth::constant_time_eq;
use crate::orch_idem::{Begin, StoredReply};
use crate::orch_state::OrchState;

/// Header with which a caller says it acts for an agent session (and not for the user).
pub const AGENT_SESSION_HEADER: &str = "x-dirigent-agent-session";
/// Header that makes a mutating request repeatable.
pub const IDEMPOTENCY_HEADER: &str = "idempotency-key";
/// The one local user of this server.
const LOCAL_USER: &str = "local";
/// Longest id taken from a header or a path.
const MAX_ID_BYTES: usize = 128;

/// An error on the wire: `{"code": "...", "message": "..."}`, the shape of `ApiError` with a code string of its own.
#[derive(Debug, Serialize)]
pub struct OrchHttpError {
    code: &'static str,
    message: String,
    #[serde(skip)]
    status: StatusCode,
}

impl OrchHttpError {
    /// An error from its parts. The message never carries request text, paths or engine output.
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), status }
    }

    /// `403 forbidden`.
    pub fn forbidden(message: &'static str) -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden", message)
    }

    /// `400 bad_request`.
    pub fn bad_request(message: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }
}

impl IntoResponse for OrchHttpError {
    fn into_response(self) -> Response {
        (self.status, Json(&self)).into_response()
    }
}

impl From<crate::error::HttpError> for OrchHttpError {
    fn from(error: crate::error::HttpError) -> Self {
        use dirigent_protocol::api::ErrorCode as C;
        let code = match error.0.code {
            C::Unauthorized => "unauthorized",
            C::Forbidden => "forbidden",
            C::NotFound => "not_found",
            C::BadRequest => "bad_request",
            C::Conflict => "conflict",
            C::RateLimited => "rate_limited",
            C::AgentUnavailable => "agent_unavailable",
            C::Unsupported => "unsupported",
            C::AgentAuthRequired => "agent_auth_required",
            C::Internal => "internal",
        };
        Self::new(error.status(), code, error.0.message)
    }
}

impl From<OrchError> for OrchHttpError {
    fn from(error: OrchError) -> Self {
        use StatusCode as S;
        match error {
            OrchError::InvalidTransition { .. } => {
                Self::new(S::CONFLICT, "invalid_transition", error.to_string())
            }
            OrchError::Forbidden => Self::forbidden("this caller may not do that"),
            OrchError::NotAllowed => {
                Self::new(S::BAD_REQUEST, "not_allowed", "the request is not allowed here")
            }
            OrchError::NotFound => Self::new(S::NOT_FOUND, "not_found", "not found"),
            OrchError::Halted => Self::new(S::LOCKED, "halted", error.to_string()),
            OrchError::SandboxUnavailable => Self::new(S::CONFLICT, "sandbox_unavailable", error.to_string()),
            OrchError::Delegation(inner) => match inner {
                DelegationError::Cycle => Self::new(S::BAD_REQUEST, "delegation_cycle", inner.to_string()),
                DelegationError::TooDeep { .. } => {
                    Self::new(S::BAD_REQUEST, "delegation_too_deep", inner.to_string())
                }
                DelegationError::Halted => Self::new(S::LOCKED, "halted", inner.to_string()),
                DelegationError::Forbidden => Self::forbidden("this session may not delegate"),
            },
            OrchError::Git(detail) => {
                tracing::warn!(%detail, "orchestration git call failed");
                Self::new(S::BAD_GATEWAY, "git_failed", "the git operation failed")
            }
            OrchError::Spawn(detail) => {
                tracing::warn!(%detail, "orchestration could not start or stop a session");
                Self::new(
                    S::BAD_GATEWAY,
                    "agent_unavailable",
                    "the agent session could not be started or stopped",
                )
            }
            OrchError::Store(detail) => {
                tracing::error!(%detail, "orchestration store call failed");
                Self::new(S::INTERNAL_SERVER_ERROR, "internal", "internal error")
            }
        }
    }
}

/// The orchestration services, or `503` when they did not open at start-up.
///
/// # Errors
///
/// `503 orch_unavailable`.
pub fn orch(state: &AppState) -> Result<&Arc<OrchState>, OrchHttpError> {
    state.orch.as_ref().ok_or_else(|| {
        OrchHttpError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "orch_unavailable",
            "orchestration is not available",
        )
    })
}

/// Who calls a mutating route. Checks the CSRF header again (the guard checked it too).
///
/// # Errors
///
/// `403` for a missing or wrong CSRF token, `400` for a malformed agent session header.
pub fn caller(headers: &HeaderMap, auth: &AuthSession) -> Result<Actor, OrchHttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if supplied.is_empty() || !constant_time_eq(supplied, &auth.csrf_token) {
        return Err(OrchHttpError::forbidden("missing or invalid CSRF token"));
    }
    let Some(value) = headers.get(AGENT_SESSION_HEADER) else {
        return Ok(Actor::User(UserId::new(LOCAL_USER)));
    };
    let id = value.to_str().ok().filter(|t| valid_id(t));
    id.map(|t| Actor::Session(SessionId::new(t)))
        .ok_or_else(|| OrchHttpError::bad_request("the agent session header is not valid"))
}

/// Like [`caller`], but only the user passes: approve, reject, halt and `sandbox = off`.
///
/// # Errors
///
/// `403` for an agent session or a bad CSRF token.
pub fn require_user(headers: &HeaderMap, auth: &AuthSession) -> Result<Actor, OrchHttpError> {
    match caller(headers, auth)? {
        user @ Actor::User(_) => Ok(user),
        _ => Err(OrchHttpError::forbidden("only the user may do this")),
    }
}

/// `true` for a short id of visible ASCII without spaces.
pub fn valid_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_ID_BYTES && text.bytes().all(|b| b.is_ascii_graphic())
}

/// Parses a JSON body. The error never repeats request text.
///
/// # Errors
///
/// `400 bad_request`.
pub fn parse<T: DeserializeOwned>(body: &[u8]) -> Result<T, OrchHttpError> {
    serde_json::from_slice(body).map_err(|_| OrchHttpError::bad_request("the request body is not valid"))
}

/// The status and the JSON bytes of one answer.
#[derive(Debug, Clone)]
pub struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    /// `200` with `value` as JSON.
    ///
    /// # Errors
    ///
    /// `500` if the value cannot be serialised.
    pub fn json<T: Serialize>(value: &T) -> Result<Self, OrchHttpError> {
        let body = serde_json::to_vec(value).map_err(|_| {
            OrchHttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", "internal error")
        })?;
        Ok(Self { status: StatusCode::OK, body })
    }

    /// `204` without a body.
    #[must_use]
    pub fn no_content() -> Self {
        Self { status: StatusCode::NO_CONTENT, body: Vec::new() }
    }

    fn into_response(self, replayed: bool) -> Response {
        let mut response = (self.status, self.body).into_response();
        if self.status != StatusCode::NO_CONTENT {
            response
                .headers_mut()
                .insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
        }
        if replayed {
            response.headers_mut().insert("idempotent-replayed", header::HeaderValue::from_static("true"));
        }
        response
    }
}

/// Runs `run` once per `Idempotency-Key`: the same key and body again returns the stored answer byte for byte, the
/// same key with another body (or route) is `409`. Only `2xx` answers are stored; an error frees the key, so a retry
/// after `423 halted` is a new attempt. Without the header `run` just runs.
///
/// # Errors
///
/// `400` for a bad key, `409` for a reused or busy key, `429` when the key table is full, and what `run` returns.
pub async fn once<F, Fut>(
    state: &AppState,
    auth: &AuthSession,
    headers: &HeaderMap,
    route: &str,
    body: &Bytes,
    run: F,
) -> Result<Response, OrchHttpError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Reply, OrchHttpError>>,
{
    let Some(raw) = headers.get(IDEMPOTENCY_HEADER) else {
        return Ok(run().await?.into_response(false));
    };
    let key = raw
        .to_str()
        .ok()
        .filter(|k| valid_id(k))
        .ok_or_else(|| OrchHttpError::bad_request("the Idempotency-Key header is not valid"))?;
    let idem = &orch(state)?.idem;
    match idem.begin(&auth.token_hash, key, route, body) {
        Begin::Replay(StoredReply { status, body }) => {
            let status = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            Ok(Reply { status, body }.into_response(true))
        }
        Begin::Reused => Err(OrchHttpError::new(
            StatusCode::CONFLICT,
            "idempotency_key_reused",
            "this Idempotency-Key was used for a different request",
        )),
        Begin::Busy => Err(OrchHttpError::new(
            StatusCode::CONFLICT,
            "idempotency_in_progress",
            "a request with this Idempotency-Key is still running",
        )),
        Begin::Full => Err(OrchHttpError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "too many Idempotency-Keys are in use; try again later",
        )),
        Begin::Fresh(slot) => {
            let reply = run().await?;
            slot.complete(StoredReply { status: reply.status.as_u16(), body: reply.body.clone() });
            Ok(reply.into_response(false))
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn session() -> AuthSession {
        AuthSession {
            token_hash: "hash".to_owned(),
            csrf_token: "csrf-secret".to_owned(),
            created_at_ms: 1,
            expires_at_ms: 2,
            last_seen_ms: 1,
        }
    }

    fn headers(csrf: Option<&str>) -> HeaderMap {
        let mut map = HeaderMap::new();
        if let Some(value) = csrf {
            map.insert(CSRF_HEADER, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    /// The handlers check the CSRF token again after the session guard: `caller` and `require_user` (the approve and
    /// reject gate) refuse a missing, empty or wrong token with 403, and accept the right one. The route test cannot
    /// see this check alone, because the guard in front of the route refuses the same requests first.
    #[test]
    fn caller_and_require_user_check_the_csrf_token_themselves() {
        let auth = session();
        for bad in [None, Some(""), Some("wrong")] {
            let h = headers(bad);
            assert_eq!(caller(&h, &auth).unwrap_err().status, StatusCode::FORBIDDEN, "caller with {bad:?}");
            assert_eq!(
                require_user(&h, &auth).unwrap_err().status,
                StatusCode::FORBIDDEN,
                "require_user with {bad:?}"
            );
        }
        let ok = headers(Some("csrf-secret"));
        assert!(matches!(caller(&ok, &auth), Ok(Actor::User(_))));
        assert!(matches!(require_user(&ok, &auth), Ok(Actor::User(_))));
    }
}
