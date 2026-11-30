//! Session lifecycle: archive, restore and delete, and what happens when a driver starts.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{Ack, ErrorCode, SessionRef};
use dirigent_protocol::routes;
use dirigent_store::DetailPatch;
use dirigent_types::{
    AgentCapabilities, SessionEvent, SessionEventKind, SessionId, SessionInfo, SessionState,
};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::{blocking, now_ms};

/// How long a delete waits for a running agent to stop before it deletes the session anyway.
const DELETE_WAIT: Duration = Duration::from_secs(3);

/// How often a delete polls for the agent to stop.
const DELETE_POLL: Duration = Duration::from_millis(50);

/// Called once a driver has started and its command channel is installed. Stores the capabilities and the agent's
/// session id, then publishes `CapabilitiesChanged`. Failures are logged; the session keeps running.
pub async fn on_driver_started(
    state: &AppState,
    id: &SessionId,
    caps: AgentCapabilities,
    agent_session_id: Option<String>,
) {
    let store = Arc::clone(&state.store);
    let sid = id.clone();
    let stored = blocking(move || {
        if let Some(agent) = agent_session_id {
            store.set_agent_session_id(&sid, &agent)?;
        }
        store.put_detail(&sid, &DetailPatch { capabilities: Some(caps), ..DetailPatch::default() })
    })
    .await;
    if let Err(err) = stored {
        tracing::error!(session = %id, error = %err.0.message, "could not store agent capabilities");
        return;
    }
    if let Err(err) = state.sessions.emit(id, vec![SessionEventKind::CapabilitiesChanged(caps)]).await {
        tracing::error!(session = %id, error = %err.0.message, "could not publish agent capabilities");
    }
}

/// The lifecycle routes: archive, restore and delete.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::ARCHIVE_SESSION, post(archive))
        .route(routes::RESTORE_SESSION, post(restore))
        .route(routes::DELETE_SESSION, post(delete))
}

/// Reads one stored session.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Internal` for store failures.
async fn load(state: &AppState, id: &SessionId) -> Result<SessionInfo, HttpError> {
    let store = Arc::clone(&state.store);
    let sid = id.clone();
    blocking(move || store.get_session(&sid))
        .await?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))
}

/// Publishes a server-side event that is not stored in the session log.
fn publish(state: &AppState, id: &SessionId, kind: SessionEventKind) {
    state.hub.publish(SessionEvent { session_id: id.clone(), kind });
}

/// `POST /api/v1/sessions/archive`: stops a live idle session's agent and hides the session. Idempotent.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` while it starts, runs or waits for a permission.
async fn archive(State(state): State<AppState>, Json(req): Json<SessionRef>) -> Result<Json<Ack>, HttpError> {
    let id = req.session_id;
    let info = load(&state, &id).await?;
    if matches!(info.state, SessionState::Starting | SessionState::Running | SessionState::AwaitingPermission)
    {
        return Err(HttpError::new(ErrorCode::Conflict, "the session is busy; wait for it to finish"));
    }
    if info.archived_at_ms.is_some() {
        return Ok(Json(Ack::OK));
    }
    if state.sessions.is_live(&id) {
        state.sessions.close(&id).await?;
    }
    let now = now_ms();
    let store = Arc::clone(&state.store);
    let sid = id.clone();
    blocking(move || store.set_archived(&sid, Some(now))).await?;
    publish(&state, &id, SessionEventKind::ArchivedChanged { archived_at_ms: Some(now) });
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/restore`: brings an archived session back into the active list. Idempotent.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Internal` for store failures.
async fn restore(State(state): State<AppState>, Json(req): Json<SessionRef>) -> Result<Json<Ack>, HttpError> {
    let id = req.session_id;
    let info = load(&state, &id).await?;
    if info.archived_at_ms.is_none() {
        return Ok(Json(Ack::OK));
    }
    let store = Arc::clone(&state.store);
    let sid = id.clone();
    blocking(move || store.set_archived(&sid, None)).await?;
    publish(&state, &id, SessionEventKind::ArchivedChanged { archived_at_ms: None });
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/delete`: stops a running agent (waiting up to [`DELETE_WAIT`]), removes the session with
/// its events, queue and links, and removes the files of attachments nothing else uses.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` while it is still starting, `Internal` for store failures.
async fn delete(State(state): State<AppState>, Json(req): Json<SessionRef>) -> Result<Json<Ack>, HttpError> {
    let id = req.session_id;
    load(&state, &id).await?;
    if state.sessions.is_live(&id) {
        state.sessions.close(&id).await?;
        wait_until_stopped(&state, &id).await;
    }
    let store = Arc::clone(&state.store);
    let sid = id.clone();
    let unused = blocking(move || store.delete_session_full(&sid)).await?;
    crate::attachments::remove_files(&state, unused);
    publish(&state, &id, SessionEventKind::Deleted);
    tracing::info!(target: "audit", session = %id, "session deleted");
    Ok(Json(Ack::OK))
}

/// Polls until the session's driver is gone from this process, for at most [`DELETE_WAIT`].
async fn wait_until_stopped(state: &AppState, id: &SessionId) {
    let deadline = tokio::time::Instant::now() + DELETE_WAIT;
    while state.sessions.is_live(id) {
        if tokio::time::Instant::now() >= deadline {
            tracing::warn!(session = %id, "agent did not stop within the delete wait; deleting anyway");
            return;
        }
        tokio::time::sleep(DELETE_POLL).await;
    }
}
