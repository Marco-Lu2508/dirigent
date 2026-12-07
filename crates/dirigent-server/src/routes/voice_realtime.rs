//! `GET /api/v1/voice/realtime` (P5 PFM5): the WebSocket of the realtime companion.
//!
//! The upgrade runs behind `guard::require_session` (cookie, then Origin against Host when the header is present).
//! Before the upgrade the route answers `409 not_configured` when no provider key is stored (or no provider is wired),
//! and `409 conflict` when this browser session already has a relay: one relay per session. The key is read from the
//! secret store here and handed to the provider seam; it is in no frame, no log and no error text.
//!
//! Wire: the first frame is `start` (model and voice from the allow-lists of `voice.realtime`). The browser sends
//! `audio` JSON frames (base64 PCM16) or binary frames of raw PCM16, at most 64 KiB each; the server answers with
//! typed JSON frames only. See `crate::realtime::relay` for the loop and `crate::realtime::live` for the buffers.

use std::sync::Arc;

use axum::Extension;
use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use dirigent_protocol::api::{ApiError, ErrorCode};
use dirigent_protocol::routes;
use dirigent_store::AuthSession;
use dirigent_types::VoiceProvider;
use dirigent_voice::realtime::{Limits, MAX_AUDIO_FRAME_BYTES};
use serde_json::json;

use super::voice::stored_key;
use crate::app::AppState;
use crate::realtime::host::VoiceTools;
use crate::realtime::relay::{self, Session};

/// Largest WebSocket message the relay reads: a full audio frame as base64 text plus the JSON around it.
const MAX_MESSAGE_BYTES: usize = 2 * MAX_AUDIO_FRAME_BYTES;

/// The realtime route.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::VOICE_REALTIME, get(upgrade))
}

/// `409 not_configured`: no key is stored or no provider implementation is wired.
fn not_configured() -> Response {
    let body = json!({ "code": "not_configured", "message": "the realtime companion is not configured" });
    (StatusCode::CONFLICT, Json(body)).into_response()
}

/// Checks the preconditions, then upgrades and hands the socket to the relay.
async fn upgrade(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    ws: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Some(key) = stored_key(&state, VoiceProvider::OpenAi) else { return not_configured() };
    let Some(provider) = state.realtime.provider() else { return not_configured() };
    let Some(slot) = state.realtime.try_acquire(&auth.token_hash) else {
        let body =
            ApiError { code: ErrorCode::Conflict, message: "a realtime session is already open".to_owned() };
        return (StatusCode::CONFLICT, Json(body)).into_response();
    };
    let ws = match ws {
        Ok(ws) => ws,
        Err(rejection) => return rejection.into_response(),
    };
    let settings = state.settings.get().voice.realtime.clone();
    let session = Session {
        limits: Limits::from_settings(&settings),
        settings,
        key,
        provider,
        clock: state.realtime.clock(),
        tools: Arc::new(VoiceTools::new(state.clone())),
        _slot: slot,
    };
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| relay::run(session, socket))
}
