//! The CLI ask route (`POST /api/v1/cli/ask`) used by `dirigent ask`.
//!
//! The prompt goes through the same path as the browser's prompt route ([`crate::commands::prompt`]). A new session
//! is created on the agent and waited on until it is idle; an existing session is continued. Authentication is the
//! guard of every `/api/v1` route, so this route adds no auth path of its own.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::routes;
use dirigent_types::{AgentId, AskRequest, AskResponse, SessionId};

use crate::app::AppState;
use crate::commands;
use crate::error::HttpError;
use crate::resume;
use crate::sessions::{NewSession, blocking};

/// Largest prompt accepted, in bytes. Larger prompts are refused before they reach an agent.
pub const MAX_PROMPT_BYTES: usize = 256 * 1024;

/// The routes of the CLI ask endpoint.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new().route(routes::CLI_ASK, post(ask))
}

/// `POST /api/v1/cli/ask`: sends one prompt to one agent and answers the session and the turn it started.
///
/// The turn identifier is a fresh id for the client's reply: the event stream carries no turn id, so the client
/// filters the stream by session.
///
/// # Errors
///
/// `NotFound` for an unknown agent or session; `BadRequest` for an empty or oversize prompt; `Unsupported` (422)
/// for a model choice, which new sessions cannot take yet; `Conflict` for an imported (read-only), archived or
/// busy session, or a queue with items; `AgentUnavailable` when a new session's agent fails to start.
pub async fn ask(
    State(state): State<AppState>,
    Json(req): Json<AskRequest>,
) -> Result<Json<AskResponse>, HttpError> {
    validate(&state, &req)?;
    let session = match req.session.as_deref() {
        Some(existing) => {
            let id = SessionId::new(existing.to_owned());
            ensure_exists(&state, &id).await?;
            id
        }
        None => start_session(&state, &req.agent, req.model.is_some()).await?,
    };
    commands::prompt(&state, &session, req.prompt, Vec::new()).await?;
    Ok(Json(AskResponse { session: session.as_str().to_owned(), turn: uuid::Uuid::now_v7().to_string() }))
}

/// Refuses a request the handler cannot serve, before any session is created or any prompt is sent.
fn validate(state: &AppState, req: &AskRequest) -> Result<(), HttpError> {
    if !state.sessions.agents().iter().any(|info| info.id.as_str() == req.agent) {
        return Err(HttpError::new(ErrorCode::NotFound, "agent not found"));
    }
    if req.prompt.trim().is_empty() {
        return Err(HttpError::new(ErrorCode::BadRequest, "prompt is empty"));
    }
    if req.prompt.len() > MAX_PROMPT_BYTES {
        return Err(HttpError::new(
            ErrorCode::BadRequest,
            format!("prompt is larger than {MAX_PROMPT_BYTES} bytes"),
        ));
    }
    Ok(())
}

/// `NotFound` unless the session is stored.
async fn ensure_exists(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    let store = Arc::clone(&state.store);
    let target = id.clone();
    let found = blocking(move || store.get_session(&target)).await?;
    if found.is_none() {
        return Err(HttpError::new(ErrorCode::NotFound, "session not found"));
    }
    Ok(())
}

/// Creates a session on `agent` with the agent's defaults and waits until its driver is idle, so the prompt that
/// follows is not refused as "still starting". A model choice is refused: the session creation has no model field.
async fn start_session(state: &AppState, agent: &str, has_model: bool) -> Result<SessionId, HttpError> {
    if has_model {
        return Err(HttpError::new(
            ErrorCode::Unsupported,
            "choosing a model for a new session is not supported yet",
        ));
    }
    let info = state
        .sessions
        .create_with(NewSession {
            agent_id: AgentId::new(agent.to_owned()),
            cwd: None,
            project_id: None,
            profile: None,
            resume: None,
            sandbox: None,
        })
        .await?;
    resume::wait_until_idle(state, &info.id).await?;
    Ok(info.id)
}
