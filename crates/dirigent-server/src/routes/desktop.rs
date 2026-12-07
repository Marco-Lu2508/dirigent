//! Computer-use routes (P5 PFM1): `GET /api/v1/desktop/status`, `POST /api/v1/desktop/start` and
//! `POST /api/v1/desktop/stop`.
//!
//! The sandbox gate sits inside `Supervisor::start`: outside the sandbox image, or with `desktop.enabled` off, a
//! start answers 409 `not_sandboxed` or `disabled` before any process is spawned. These routes add no
//! authentication of their own: they sit behind the server's session and CSRF checks like every other route, and are
//! network-exposed exactly as far as that server auth is. Error bodies carry a fixed code and sentence only.
//! Frames are published to the event hub as `GlobalEvent::Desktop`; they are not a route.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_desktop::InputFactory;
use dirigent_desktop::{DesktopError, Gate, Status, Supervisor, SupervisorConfig, X11Source};
use dirigent_desktop::{FrameSink, SourceFactory};
use dirigent_protocol::api::{DesktopStartRequest, DesktopStatus};
use dirigent_protocol::routes;
use dirigent_types::{DesktopEvent, GlobalEvent};
use serde_json::json;

use crate::app::AppState;
use crate::hub::EventHub;

/// Test seams of the desktop service; every `None` is the production value.
#[derive(Default)]
pub struct DesktopSeams {
    /// The sandbox gate; `None` reads the real environment and `/.dockerenv`.
    pub gate: Option<Gate>,
    /// The Xvfb program and the lock and socket directories; `None` is `Xvfb` on `PATH` with `/tmp`.
    pub config: Option<SupervisorConfig>,
    /// Opens a frame source for a display; `None` is the `x11rb` connection.
    pub factory: Option<SourceFactory>,
    /// Opens the XTEST sink of a display; `None` is the `x11rb` connection. A test passes a fake to see the events.
    pub input: Option<InputFactory>,
}

/// Builds the supervisor whose frames go to `hub`.
pub(crate) fn build(seams: DesktopSeams, hub: &Arc<EventHub>) -> Arc<Supervisor> {
    let hub = Arc::clone(hub);
    let sink: Arc<dyn FrameSink> = Arc::new(move |event: DesktopEvent| publish(&hub, event));
    let supervisor = Supervisor::new(
        seams.gate.unwrap_or_else(Gate::real),
        seams.config.unwrap_or_else(SupervisorConfig::production),
        seams.factory.unwrap_or_else(X11Source::factory),
        sink,
    );
    Arc::new(match seams.input {
        Some(input) => supervisor.with_input(input),
        None => supervisor,
    })
}

/// Publishes one desktop event. A frame is live-only: the replay ring keeps a frame without picture under its
/// number, and nothing is queued while no connection listens. A slow connection lags and is told to resync by the
/// WebSocket loop, so the broadcast buffer is the bound.
fn publish(hub: &EventHub, event: DesktopEvent) {
    match &event {
        DesktopEvent::Frame { seq, width, height, .. } => {
            let stand_in =
                DesktopEvent::Frame { seq: *seq, width: *width, height: *height, jpeg_b64: String::new() };
            hub.publish_transient(GlobalEvent::Desktop(event), GlobalEvent::Desktop(stand_in));
        }
        DesktopEvent::Stopped { .. } => {
            hub.publish_global(GlobalEvent::Desktop(event));
        }
    }
}

/// The desktop routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::DESKTOP_STATUS, get(status))
        .route(routes::DESKTOP_START, post(start))
        .route(routes::DESKTOP_STOP, post(stop))
}

/// The status body from the settings, the gate and the supervisor.
async fn current(state: &AppState) -> DesktopStatus {
    let Status { running, width, height } = state.desktop.status().await;
    DesktopStatus {
        enabled: state.settings.get().desktop.enabled,
        sandboxed: state.desktop.sandboxed(),
        running,
        width,
        height,
    }
}

/// `GET /api/v1/desktop/status`.
async fn status(State(state): State<AppState>) -> Json<DesktopStatus> {
    Json(current(&state).await)
}

/// `POST /api/v1/desktop/start`: 409 `not_sandboxed` or `disabled` when the gate refuses.
async fn start(State(state): State<AppState>, Json(body): Json<DesktopStartRequest>) -> Response {
    let settings = state.settings.get();
    match state.desktop.start(&settings.desktop, body.width, body.height).await {
        Ok(_) => Json(current(&state).await).into_response(),
        Err(err) => refusal(err),
    }
}

/// `POST /api/v1/desktop/stop`: stops the desktop, 204 whether or not one ran.
async fn stop(State(state): State<AppState>) -> StatusCode {
    state.desktop.stop().await;
    StatusCode::NO_CONTENT
}

/// The HTTP answer of a desktop error: a stable code and the fixed sentence of the error.
fn refusal(err: DesktopError) -> Response {
    let status = match err {
        DesktopError::NotSandboxed | DesktopError::Disabled | DesktopError::AlreadyRunning => {
            StatusCode::CONFLICT
        }
        DesktopError::BadSize => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(json!({ "code": err.code(), "message": err.to_string() }))).into_response()
}
