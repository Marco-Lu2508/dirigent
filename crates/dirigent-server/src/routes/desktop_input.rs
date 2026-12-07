//! `POST /api/v1/desktop/input` (P5 PFM2): one input event for the virtual desktop.
//!
//! Order of the checks: the body is parsed (`422` `bad_input`), a desktop must run (`409` `not_running`), the session's
//! token bucket of 50 events per second passes the event (`429` `rate_limited`), and the event goes to the XTEST sink.
//! The guard middleware checks the pairing, the Origin and the CSRF header on this `POST`. The event goes to the
//! supervisor's XTEST sink (see [`send`]); `501` `unsupported` only when no sink can be built for the running display.
//! Error bodies carry a stable code and a fixed sentence only.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use dirigent_desktop::input::{Action, InputError, RateLimiter, keysym_of_name};
use dirigent_protocol::api::DesktopInput;
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use serde_json::json;

use crate::app::AppState;

/// Largest accepted body in bytes; one input event is far smaller.
const BODY_MAX_BYTES: usize = 1024;
/// Session count above which the limiter table is emptied, so it cannot grow without bound.
const LIMITER_TABLE_MAX: usize = 4096;

/// The router of the input route.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::DESKTOP_INPUT, post(input).layer(DefaultBodyLimit::max(BODY_MAX_BYTES)))
}

/// One token bucket per session, keyed by the session's token hash. Process memory only.
fn limiters() -> &'static Mutex<HashMap<String, RateLimiter>> {
    static LIMITERS: OnceLock<Mutex<HashMap<String, RateLimiter>>> = OnceLock::new();
    LIMITERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The clock of the limiters: time since the first call.
fn elapsed() -> Duration {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed()
}

/// Takes one token of the session's bucket.
fn take_token(session: &str) -> Result<(), InputError> {
    let now = elapsed();
    let Ok(mut table) = limiters().lock() else { return Err(InputError::RateLimited) };
    if table.len() > LIMITER_TABLE_MAX && !table.contains_key(session) {
        table.clear();
    }
    table.entry(session.to_owned()).or_insert_with(|| RateLimiter::new(now)).take(now)
}

/// Sends one action to the virtual screen through the supervisor's XTEST sink. [`InputError::Unsupported`] (answered
/// as `501`) only when no sink can be built for the running display.
async fn send(state: &AppState, action: Action) -> Result<(), InputError> {
    state.desktop.send_input(action).await
}

/// Converts the wire body to an action. Unknown key names are refused here.
fn to_action(body: DesktopInput) -> Result<Action, InputError> {
    Ok(match body {
        DesktopInput::Key { key, down } => {
            Action::Key { keysym: keysym_of_name(&key).ok_or(InputError::UnknownKeysym)?, down }
        }
        DesktopInput::Move { x, y } => Action::Move { x, y },
        DesktopInput::Button { button, down } => Action::Button { button, down },
        DesktopInput::Scroll { dx, dy } => Action::Scroll { dx, dy },
    })
}

/// `POST /api/v1/desktop/input`.
async fn input(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    body: Bytes,
) -> Response {
    let Ok(parsed) = serde_json::from_slice::<DesktopInput>(&body) else {
        return refusal(StatusCode::UNPROCESSABLE_ENTITY, "bad_input", "the input event is not valid");
    };
    if !state.desktop.status().await.running {
        return refusal(StatusCode::CONFLICT, "not_running", "no desktop is running");
    }
    if let Err(err) = take_token(&auth.token_hash) {
        return inner(err);
    }
    let action = match to_action(parsed) {
        Ok(action) => action,
        Err(err) => return inner(err),
    };
    match send(&state, action).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => inner(err),
    }
}

/// The HTTP answer of an input error.
fn inner(err: InputError) -> Response {
    let status = match err {
        InputError::Unsupported => StatusCode::NOT_IMPLEMENTED,
        InputError::UnknownKeysym | InputError::BadCoordinate | InputError::BadButton => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        InputError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        InputError::SinkFailed => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refusal(status, err.code(), &err.to_string())
}

/// A typed JSON error with a stable code and a fixed message.
fn refusal(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "code": code, "message": message }))).into_response()
}
