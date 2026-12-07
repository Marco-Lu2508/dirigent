//! Routes of the capabilities service (P4 PB16): the snapshot of an agent's installed capabilities and a forced probe.
//!
//! `GET` takes the `kinds` filter from the query string only; the route never takes a command or a path from the
//! client. Every mutating handler checks the CSRF header against the session token. Errors carry the error kind;
//! the stderr of a failed listing is cut to 500 characters, and no command line or environment reaches a response.

use axum::extract::{Extension, Path as AxPath, RawQuery, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_drivers::capabilities::CapabilityError;
use dirigent_protocol::api::CapabilitiesResponse;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_store::AuthSession;
use dirigent_types::{CapabilityInventory, CapabilityKind};
use serde::Serialize;

use crate::app::AppState;
use crate::auth::constant_time_eq;

/// Longest stderr text sent to the client, in characters.
const MAX_STDERR_CHARS: usize = 500;

/// An error on the wire: a stable kind, a fixed message and, for a failed listing, the cut stderr.
#[derive(Debug, Serialize)]
pub struct CapabilityErrorBody {
    /// Stable error kind, for example `timeout` or `failed`.
    code: &'static str,
    /// Fixed text the UI can show.
    message: &'static str,
    /// Start of the listing command's stderr, present only for `failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    stderr: Option<String>,
}

/// A status and its body.
struct HttpError {
    status: StatusCode,
    body: CapabilityErrorBody,
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

/// Builds an error without stderr.
fn fail(status: StatusCode, code: &'static str, message: &'static str) -> HttpError {
    HttpError { status, body: CapabilityErrorBody { code, message, stderr: None } }
}

/// The agent is not configured.
fn unknown_agent() -> HttpError {
    fail(StatusCode::NOT_FOUND, "unknown_agent", "no agent with this id")
}

/// CSRF check of a mutating handler: the header must equal the session token, compared in constant time.
fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), HttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(fail(StatusCode::FORBIDDEN, "forbidden", "missing or invalid CSRF token"))
    }
}

/// Reads the `kinds` values of the query. Each value is one kind name or a comma-separated list of them; a name that
/// is not a capability kind is a typed 400. No other query key is read.
fn parse_kinds(raw: Option<&str>) -> Result<Vec<CapabilityKind>, HttpError> {
    let mut kinds = Vec::new();
    for pair in raw.unwrap_or_default().split('&') {
        let Some((key, value)) = pair.split_once('=') else { continue };
        if key != "kinds" {
            continue;
        }
        for name in value.split(',').filter(|name| !name.is_empty()) {
            let kind =
                serde_json::from_value::<CapabilityKind>(serde_json::Value::String(name.to_owned()))
                    .map_err(|_| fail(StatusCode::BAD_REQUEST, "unknown_kind", "unknown capability kind"))?;
            kinds.push(kind);
        }
    }
    Ok(kinds)
}

/// Keeps the entries of the requested kinds; an empty request keeps every entry.
fn filter(mut inventory: CapabilityInventory, kinds: &[CapabilityKind]) -> CapabilityInventory {
    if !kinds.is_empty() {
        inventory.items.retain(|item| kinds.contains(&item.kind));
    }
    inventory
}

/// The stderr text as the client may see it: at most [`MAX_STDERR_CHARS`] characters.
fn cut_stderr(text: &str) -> String {
    text.chars().take(MAX_STDERR_CHARS).collect()
}

/// Maps every probe failure to a status and kind. No variant carries the command line or the environment.
fn probe_failure(error: &CapabilityError) -> HttpError {
    use CapabilityError as E;
    match error {
        E::Timeout => fail(StatusCode::GATEWAY_TIMEOUT, "timeout", "the listing command timed out"),
        E::OutputTooLarge => {
            fail(StatusCode::BAD_GATEWAY, "output_too_large", "the listing command printed too much output")
        }
        E::Refused(_) => fail(StatusCode::UNPROCESSABLE_ENTITY, "refused", "the listing command was refused"),
        E::NotFound(_) => {
            fail(StatusCode::UNPROCESSABLE_ENTITY, "not_found", "the agent executable was not found")
        }
        E::Privileged => fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "privileged",
            "the listing command does not run as a privileged user",
        ),
        E::Unsupported(_) => {
            fail(StatusCode::UNPROCESSABLE_ENTITY, "unsupported", "this agent has no listing command")
        }
        E::Spawn(_) => fail(StatusCode::BAD_GATEWAY, "spawn", "the listing command could not run"),
        E::Failed { stderr, .. } => HttpError {
            status: StatusCode::BAD_GATEWAY,
            body: CapabilityErrorBody {
                code: "failed",
                message: "the listing command failed",
                stderr: Some(cut_stderr(stderr)),
            },
        },
        E::Parse(_) => fail(StatusCode::BAD_GATEWAY, "parse", "the listing output was not understood"),
        E::TooManyEntries => {
            fail(StatusCode::UNPROCESSABLE_ENTITY, "too_many_entries", "the listing holds too many entries")
        }
    }
}

/// `GET capabilities/{agent}`: the cached snapshot, filtered by the `kinds` query.
async fn list(
    State(state): State<AppState>,
    AxPath(agent): AxPath<String>,
    RawQuery(raw): RawQuery,
) -> Result<Json<CapabilitiesResponse>, HttpError> {
    let cache = state.capabilities.get(&agent).ok_or_else(unknown_agent)?;
    let kinds = parse_kinds(raw.as_deref())?;
    let inventory = cache.get().await.map_err(|error| probe_failure(&error))?;
    Ok(Json(CapabilitiesResponse { inventory: filter(inventory, &kinds) }))
}

/// `POST capabilities/{agent}/refresh`: forces a probe and returns the new snapshot.
async fn refresh(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    headers: HeaderMap,
    AxPath(agent): AxPath<String>,
) -> Result<Json<CapabilitiesResponse>, HttpError> {
    check_csrf(&headers, &auth)?;
    let cache = state.capabilities.get(&agent).ok_or_else(unknown_agent)?;
    let inventory = cache.refresh().await.map_err(|error| probe_failure(&error))?;
    Ok(Json(CapabilitiesResponse { inventory }))
}

/// The routes of this service.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::CAPABILITIES_LIST, get(list))
        .route(routes::CAPABILITIES_REFRESH, post(refresh))
}
