//! Pass-through session routes: controls, question answers, sub-agent actions and extension commands.
//!
//! Each route checks that the session is live in this process, sends one [`SessionCommand`] with a reply channel
//! through the session's command channel and waits for the driver's answer. A driver that lacks the feature answers
//! `Unsupported`, which becomes 422 `unsupported`; the server never fakes success.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_drivers::{DriverError, SessionCommand};
use dirigent_protocol::api::{
    Ack, ErrorCode, ExtensionRequest, QuestionAnswerRequest, SetControlRequest, SubagentActionRequest,
};
use dirigent_protocol::routes;
use dirigent_types::{ExtensionResult, SessionId};
use tokio::sync::oneshot;

use crate::app::AppState;
use crate::error::HttpError;

/// Maps a [`DriverError`] to the HTTP error of contract section 6: `NotFound`, `Spawn`, `Protocol` and `Exited` are
/// `agent_unavailable`, `Busy` and `NoActiveTurn` are `conflict`, `Closed` is `not_found`, `Unsupported` is
/// `unsupported`, `Rejected` is `bad_request` and `AuthRequired` is `agent_auth_required`.
pub(crate) fn contract_error(err: &DriverError) -> HttpError {
    match err {
        DriverError::Closed => HttpError::new(ErrorCode::NotFound, "session is closed"),
        other => crate::commands::driver_error(other),
    }
}

/// Sends the command built by `build` to the live session and waits for its reply.
pub(crate) async fn dispatch<T>(
    state: &AppState,
    id: &SessionId,
    build: impl FnOnce(oneshot::Sender<Result<T, DriverError>>) -> SessionCommand,
) -> Result<T, HttpError> {
    crate::resume::ensure_live(state, id).await?;
    let (commands, _caps) = state
        .sessions
        .live_commands(id)
        .ok_or_else(|| HttpError::new(ErrorCode::Conflict, "session is still starting"))?;
    let closed = || HttpError::new(ErrorCode::NotFound, "session is closed");
    let (reply, answer) = oneshot::channel();
    commands.send(build(reply)).await.map_err(|_| closed())?;
    match answer.await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(contract_error(&err)),
        Err(_) => Err(closed()),
    }
}

/// `POST /api/v1/sessions/control`: changes one session control (model, reasoning, mode and so on).
///
/// # Errors
///
/// `NotFound` for an unknown session, `Conflict` while it starts, the driver's mapped error otherwise.
pub async fn set_control(
    State(state): State<AppState>,
    Json(req): Json<SetControlRequest>,
) -> Result<Json<Ack>, HttpError> {
    let SetControlRequest { session_id, control_id, value } = req;
    dispatch(&state, &session_id, |reply| SessionCommand::SetControl { control_id, value, reply }).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/question`: answers a question the agent asked.
///
/// # Errors
///
/// As [`set_control`].
pub async fn answer_question(
    State(state): State<AppState>,
    Json(req): Json<QuestionAnswerRequest>,
) -> Result<Json<Ack>, HttpError> {
    let QuestionAnswerRequest { session_id, request_id, answer } = req;
    dispatch(&state, &session_id, |reply| SessionCommand::AnswerQuestion { request_id, answer, reply })
        .await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/subagent`: steers, cancels or removes a sub-agent.
///
/// # Errors
///
/// As [`set_control`].
pub async fn subagent_action(
    State(state): State<AppState>,
    Json(req): Json<SubagentActionRequest>,
) -> Result<Json<Ack>, HttpError> {
    let SubagentActionRequest { session_id, subagent_id, action } = req;
    dispatch(&state, &session_id, |reply| SessionCommand::Subagent { subagent_id, action, reply }).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/sessions/extension`: goal, autonomy, refinement and heartbeat commands.
///
/// # Errors
///
/// As [`set_control`].
pub async fn extension(
    State(state): State<AppState>,
    Json(req): Json<ExtensionRequest>,
) -> Result<Json<ExtensionResult>, HttpError> {
    let ExtensionRequest { session_id, command } = req;
    let result = dispatch(&state, &session_id, |reply| SessionCommand::Extension { command, reply }).await?;
    Ok(Json(result))
}

/// The pass-through routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::SESSION_CONTROL, post(set_control))
        .route(routes::ANSWER_QUESTION, post(answer_question))
        .route(routes::SUBAGENT_ACTION, post(subagent_action))
        .route(routes::SESSION_EXTENSION, post(extension))
}
