//! Resuming a stored session whose agent process is gone: lazy resume on the first prompt or command, and the explicit
//! `RESUME_SESSION` route. Both start the driver with the stored agent session, or without one and with a notice.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{Ack, ErrorCode, SessionRef};
use dirigent_protocol::routes;
use dirigent_types::{AgentBinding, NoticeLevel, SessionEventKind, SessionId, SessionState, TranscriptItem};
use tokio::sync::Mutex;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hooks::TurnTracker;
use crate::sessions::{Live, blocking};

/// How long a resume waits for the driver to reach `Idle`.
const START_LIMIT: Duration = Duration::from_secs(30);

/// How often the stored state is polled while a driver starts.
const POLL_STEP: Duration = Duration::from_millis(50);

/// Per-session start gates: a held gate means a start is in progress for that session.
static RESUME_GATES: OnceLock<StdMutex<HashMap<SessionId, Arc<Mutex<()>>>>> = OnceLock::new();

/// Makes sure the session has a driver in this process, starting a stored session if it does not.
///
/// A live session returns at once. Otherwise the stored session is started with its earlier agent session, or
/// fresh with a warning notice when none is stored, and this waits until the driver is `Idle`. While one start is
/// in progress, other callers are refused (`Conflict`) instead of starting the agent a second time.
///
/// # Errors
///
/// `NotFound` for an unknown session; `Conflict` for an archived one ("Restore the session first.") or while
/// another start is in progress; `AgentUnavailable` when the agent is no longer configured or the driver fails to
/// start or does not reach `Idle` in time (the message names the agent or the driver's reason).
pub async fn ensure_live(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    // Archived is checked first: archiving closes the driver, and the live entry can outlive that close for a moment.
    let archived = is_archived(state, id).await?;
    if archived {
        return Err(HttpError::new(ErrorCode::Conflict, "Restore the session first."));
    }
    if state.sessions.is_live(id) {
        return Ok(());
    }
    let gate = resume_gate(id);
    let _guard =
        gate.try_lock().map_err(|_| HttpError::new(ErrorCode::Conflict, "The session is still starting."))?;
    if state.sessions.is_live(id) {
        return Ok(());
    }
    start_stored(state, id).await?;
    wait_until_idle(state, id).await
}

/// Whether the stored session is archived. `NotFound` for an unknown session.
async fn is_archived(state: &AppState, id: &SessionId) -> Result<bool, HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    let info = blocking(move || store.get_session(&target))
        .await?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))?;
    Ok(info.archived_at_ms.is_some())
}

/// The start gate of a session, created on first use.
fn resume_gate(id: &SessionId) -> Arc<Mutex<()>> {
    let map = RESUME_GATES.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut map = map.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(map.entry(id.clone()).or_default())
}

/// Stored facts a resume needs, read in one blocking call.
struct Stored {
    info: dirigent_types::SessionInfo,
    binding: Option<AgentBinding>,
    agent_session_id: Option<String>,
}

/// Registers the session as live in `Starting`, then starts its driver in the background.
async fn start_stored(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    let stored = load_stored(state, id).await?;
    let info = stored.info;
    if info.archived_at_ms.is_some() {
        return Err(HttpError::new(ErrorCode::Conflict, "Restore the session first."));
    }
    let agent_id = info.agent_id.clone();
    let driver =
        state.sessions.driver(&agent_id).filter(|driver| driver.info().available).ok_or_else(|| {
            HttpError::new(
                ErrorCode::AgentUnavailable,
                format!("agent {} is no longer configured", agent_id.as_str()),
            )
        })?;

    let resume = stored.binding.or_else(|| stored.agent_session_id.map(AgentBinding::new));
    let mut kinds = vec![SessionEventKind::StateChanged(SessionState::Starting)];
    if resume.is_none() {
        let text =
            "No earlier agent session is stored; the conversation continues with a fresh context.".to_owned();
        kinds.push(SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Warning, text }));
    }

    state.sessions.live_map().insert(
        id.clone(),
        Live {
            lock: Arc::new(Mutex::new(())),
            commands: None,
            caps: None,
            agent_session_id: None,
            turns: TurnTracker::default(),
            settling: false,
        },
    );
    if let Err(err) = state.sessions.emit(id, kinds).await {
        state.sessions.live_map().remove(id);
        return Err(err);
    }

    let manager = Arc::clone(&state.sessions);
    let sid = id.clone();
    let cwd = PathBuf::from(&info.cwd);
    let profile = info.profile.clone();
    tokio::spawn(async move { manager.start_driver(driver, sid, cwd, resume, profile).await });
    Ok(())
}

/// Reads the session row, its agent binding and its stored agent session id.
async fn load_stored(state: &AppState, id: &SessionId) -> Result<Stored, HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    blocking(move || {
        let Some(info) = store.get_session(&target)? else {
            return Ok(None);
        };
        let binding = store.agent_binding(&target)?;
        let agent_session_id = store.get_agent_session_id(&target)?;
        Ok(Some(Stored { info, binding, agent_session_id }))
    })
    .await?
    .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))
}

/// Polls the stored state until the driver reports `Idle`. A `Failed` state (or the time limit) ends the wait with
/// an error and forgets the live entry, so the next call tries the start again.
async fn wait_until_idle(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    let deadline = tokio::time::Instant::now() + START_LIMIT;
    loop {
        let store = Arc::clone(&state.store);
        let target = id.clone();
        let current = blocking(move || store.get_session(&target)).await?.map(|info| info.state);
        match current {
            Some(SessionState::Idle) => return Ok(()),
            Some(SessionState::Failed { reason }) => {
                state.sessions.live_map().remove(id);
                return Err(HttpError::new(ErrorCode::AgentUnavailable, reason));
            }
            _ => {}
        }
        if tokio::time::Instant::now() >= deadline {
            state.sessions.live_map().remove(id);
            return Err(HttpError::new(ErrorCode::AgentUnavailable, "the agent did not start in time"));
        }
        tokio::time::sleep(POLL_STEP).await;
    }
}

/// `POST /api/v1/sessions/resume`: starts a stored session that has no driver.
///
/// # Errors
///
/// `Conflict` when the session is already running; otherwise as [`ensure_live`].
async fn resume_session(
    State(state): State<AppState>,
    Json(req): Json<SessionRef>,
) -> Result<Json<Ack>, HttpError> {
    if state.sessions.is_live(&req.session_id) {
        return Err(HttpError::new(ErrorCode::Conflict, "The session is already running."));
    }
    ensure_live(&state, &req.session_id).await?;
    Ok(Json(Ack::OK))
}

/// The resume routes.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new().route(routes::RESUME_SESSION, post(resume_session))
}
