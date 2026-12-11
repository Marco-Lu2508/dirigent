//! Resuming a stored session whose agent process is gone: lazy resume on the first prompt or command, the explicit
//! `RESUME_SESSION` route, and the start-up pass that re-attaches sessions of agents that keep running on their own
//! (Prime). A re-attachable session is attached to its running agent session; any other one starts the driver with
//! the stored agent session, or without one and with a notice.

use std::collections::HashSet;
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

/// How long a resume waits for the driver to reach `Idle`: exactly the ACP handshake budget
/// ([`dirigent_acp::DEFAULT_HANDSHAKE_TIMEOUT`]). The start is abandoned only once the handshake
/// itself would have failed and killed the agent, so a retry can never race a still-handshaking
/// first start into a second agent process (and a second session lock) for the same session.
const START_LIMIT: Duration = dirigent_acp::DEFAULT_HANDSHAKE_TIMEOUT;

/// How often the stored state is polled while a driver starts.
const POLL_STEP: Duration = Duration::from_millis(50);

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
    // An imported session is read-only: no driver is started for it, so no prompt, command or resume reaches one.
    let store = Arc::clone(&state.store);
    let target = id.clone();
    let origin = blocking(move || store.session_origin(&target)).await?;
    if origin.origin == "imported" {
        return Err(HttpError::new(ErrorCode::Conflict, "This session was imported and is read-only."));
    }
    // Archived is checked first: archiving closes the driver, and the live entry can outlive that close for a moment.
    let info = stored_info(state, id).await?;
    if info.archived_at_ms.is_some() {
        return Err(HttpError::new(ErrorCode::Conflict, "Restore the session first."));
    }
    // The start slot is decided together with the live check, in one critical section. A starting session is
    // already in the live map (and may already have its command channel) while its starter waits for `Idle`; a
    // caller that took that entry as "running" would send its prompt into the start, the state would pass from
    // `Idle` to `Running` before the starter polled it, and the starter would time out with a 502.
    let _start = match claim_start(state, id) {
        Claim::Starting => return Err(HttpError::new(ErrorCode::Conflict, "The session is still starting.")),
        Claim::Live => return Ok(()),
        Claim::Granted(guard) => guard,
    };
    // An agent that keeps its sessions running (Prime) is attached to, not started again. Its session may be in a
    // turn, so this waits for the command channel rather than for `Idle`: a steer or cancel must reach that turn.
    let reattachable = crate::app::reattachable_agents(&state.sessions.drivers()).contains(&info.agent_id);
    if reattachable && state.sessions.reattach(id).await? {
        return wait_for_commands(state, id).await;
    }
    start_stored(state, id).await?;
    wait_until_idle(state, id).await
}

/// The stored session row. `NotFound` for an unknown session.
async fn stored_info(state: &AppState, id: &SessionId) -> Result<dirigent_types::SessionInfo, HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    blocking(move || store.get_session(&target))
        .await?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))
}

/// What [`claim_start`] decided.
enum Claim {
    /// Another caller is starting this session right now.
    Starting,
    /// The session runs and no start is in progress.
    Live,
    /// No start is in progress and the session does not run: the caller starts it and holds the guard meanwhile.
    Granted(StartGuard),
}

/// Marks a session as being started; dropping it frees the slot again.
struct StartGuard(SessionId);

impl Drop for StartGuard {
    fn drop(&mut self) {
        starting().remove(&self.0);
    }
}

/// The sessions whose start is in progress.
fn starting() -> std::sync::MutexGuard<'static, HashSet<SessionId>> {
    static STARTING: OnceLock<StdMutex<HashSet<SessionId>>> = OnceLock::new();
    STARTING.get_or_init(|| StdMutex::new(HashSet::new())).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks at the start slot and the live map in one critical section (no await in between), so a session that is
/// being started is never reported as live to another caller.
fn claim_start(state: &AppState, id: &SessionId) -> Claim {
    let mut set = starting();
    if set.contains(id) {
        return Claim::Starting;
    }
    if state.sessions.is_live(id) {
        return Claim::Live;
    }
    set.insert(id.clone());
    Claim::Granted(StartGuard(id.clone()))
}

/// Stored facts a resume needs, read in one blocking call.
struct Stored {
    info: dirigent_types::SessionInfo,
    binding: Option<AgentBinding>,
    agent_session_id: Option<String>,
    /// The sandbox choice the session was created with; re-applied at start.
    sandbox: Option<bool>,
}

/// Registers the session as live in `Starting`, then starts its driver in the background.
async fn start_stored(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    let stored = load_stored(state, id).await?;
    let info = stored.info;
    if info.archived_at_ms.is_some() {
        return Err(HttpError::new(ErrorCode::Conflict, "Restore the session first."));
    }
    let agent_id = info.agent_id.clone();
    // Go through the directory's prepare with the stored sandbox choice — the same path creation
    // takes — instead of a plain driver lookup: a session created in the sandbox container is
    // re-attached to a container (never silently started on the host), and a broken install is
    // refused by the preflight re-check instead of marked available blind.
    let cwd_path = PathBuf::from(&info.cwd);
    // An agent that vanished from the configuration since the session was stored is the documented
    // 502 naming it (not the directory's 404 for a never-known id): the session exists, its agent does not.
    let prepared = state.sessions.prepare_agent(&agent_id, &cwd_path, stored.sandbox).await.map_err(
        |err| match err {
            crate::catalog::DirectoryError::NotFound(_) => HttpError::new(
                ErrorCode::AgentUnavailable,
                format!("agent {} is no longer configured", agent_id.as_str()),
            ),
            other => HttpError::from(other),
        },
    )?;
    let crate::catalog::PreparedAgent { driver, start, .. } = prepared;

    let resume = stored.binding.or_else(|| stored.agent_session_id.map(AgentBinding::new));
    let mut kinds = vec![SessionEventKind::StateChanged(SessionState::Starting)];
    if resume.is_none() {
        let text =
            "No earlier agent session is stored; the conversation continues with a fresh context.".to_owned();
        kinds.push(SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Warning, text }));
    }

    let generation = state.sessions.next_generation();
    state.sessions.live_map().insert(
        id.clone(),
        Live {
            lock: Arc::new(Mutex::new(())),
            commands: None,
            caps: None,
            agent_session_id: None,
            turns: TurnTracker::default(),
            settling: false,
            generation,
        },
    );
    if let Err(err) = state.sessions.emit(id, kinds).await {
        state.sessions.live_map().remove(id);
        return Err(err);
    }

    let manager = Arc::clone(&state.sessions);
    let sid = id.clone();
    let profile = info.profile.clone();
    tokio::spawn(async move {
        manager.start_driver(driver, sid, start, resume, profile, generation).await;
    });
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
        let sandbox = store.session_sandbox(&target)?.unwrap_or(None);
        Ok(Some(Stored { info, binding, agent_session_id, sandbox }))
    })
    .await?
    .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))
}

/// Polls the stored state until the driver reports `Idle`. A `Failed` state (or the time limit) ends the wait with
/// an error and forgets the live entry, so the next call tries the start again.
pub(crate) async fn wait_until_idle(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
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

/// Waits until a re-attached driver has installed its command channel. The attach runs in the background; a failed
/// attach removes the live entry, which ends the wait.
async fn wait_for_commands(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    let deadline = tokio::time::Instant::now() + START_LIMIT;
    loop {
        if state.sessions.live_commands(id).is_some() {
            return Ok(());
        }
        if !state.sessions.is_live(id) {
            return Err(HttpError::new(ErrorCode::AgentUnavailable, "the session could not be re-attached"));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(HttpError::new(ErrorCode::Conflict, "The session is still starting."));
        }
        tokio::time::sleep(POLL_STEP).await;
    }
}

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
