//! Resuming a stored session whose agent process is gone. CV-25 starts the driver again here.
//! Until then only sessions that are live in this process can be used.

use std::sync::Arc;

use dirigent_protocol::api::ErrorCode;
use dirigent_types::{SessionId, SessionState};

use crate::app::AppState;
use crate::error::HttpError;

/// Makes sure the session has a driver in this process. A stored session whose agent can re-attach is resumed
/// here, and the call waits (bounded) until its command channel is installed.
///
/// # Errors
///
/// `NotFound` when the session cannot be resumed here, `Conflict` when a resumed driver is still starting.
pub async fn ensure_live(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    if state.sessions.is_live(id) {
        return Ok(());
    }
    if !state.sessions.reattach(id).await? {
        return Err(HttpError::new(ErrorCode::NotFound, "session not found"));
    }
    let deadline = std::time::Instant::now() + RESUME_WAIT;
    loop {
        if state.sessions.live_commands(id).is_some() {
            return Ok(());
        }
        if !state.sessions.is_live(id) {
            return Err(HttpError::new(ErrorCode::NotFound, "session could not be resumed"));
        }
        if std::time::Instant::now() >= deadline {
            return Err(HttpError::new(ErrorCode::Conflict, "session is still resuming"));
        }
        tokio::time::sleep(RESUME_POLL).await;
    }
}

/// How long a command waits for a resumed driver to install its command channel.
const RESUME_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// Poll interval while a resumed driver starts.
const RESUME_POLL: std::time::Duration = std::time::Duration::from_millis(20);

/// Starts a background task that re-attaches every stored session of a reattachable agent that was idle or busy when
/// the previous process stopped. Sessions whose re-attach fails are marked failed, never left busy.
pub(crate) fn spawn_startup(state: &AppState) {
    let manager = Arc::clone(&state.sessions);
    let store = Arc::clone(&state.store);
    let agents = crate::app::reattachable_agents(&state.sessions.drivers());
    tokio::spawn(async move {
        for agent in agents {
            let lookup = store.clone();
            let Ok(Ok(ids)) = tokio::task::spawn_blocking(move || lookup.list_sessions_by(false)).await
            else {
                continue;
            };
            for info in ids.into_iter().filter(|info| info.agent_id == agent) {
                let attached = manager.reattach(&info.id).await;
                let busy = !matches!(
                    info.state,
                    SessionState::Idle | SessionState::Closed | SessionState::Failed { .. }
                );
                if matches!(attached, Ok(false)) && busy {
                    manager.fail_stored(&info.id, "the session has no stored binding to re-attach").await;
                }
            }
        }
    });
}

/// The resume routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
