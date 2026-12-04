//! Sign-in routes: state and options, `authenticate`, `logout`, and the controls of an agent before any session.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::{AgentRef, AuthenticateRequest, ErrorCode};
use dirigent_protocol::routes;
use dirigent_types::{AuthInfo, SessionControls};

use crate::app::AppState;
use crate::error::HttpError;

/// The routes of this module.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::AUTH_INFO, post(info))
        .route(routes::AUTH_AUTHENTICATE, post(authenticate))
        .route(routes::AUTH_LOGOUT, post(logout))
        .route(routes::AGENTS_CONTROLS, post(controls))
}

fn catalog(state: &AppState) -> Result<&std::sync::Arc<super::CatalogService>, HttpError> {
    state
        .catalog
        .as_ref()
        .ok_or_else(|| HttpError::new(ErrorCode::Unsupported, "this server has no agent catalog"))
}

/// `POST /api/v1/agents/auth/info`: a level-3 probe; the sign-in state, the announced methods and every option.
///
/// # Errors
///
/// `NotFound` for an unknown agent, `AgentUnavailable` when it cannot start.
pub async fn info(
    State(state): State<AppState>,
    Json(req): Json<AgentRef>,
) -> Result<Json<AuthInfo>, HttpError> {
    Ok(Json(catalog(&state)?.auth_info(&req.agent_id).await?))
}

/// `POST /api/v1/agents/auth/authenticate`: signs in with an announced method and returns the new state.
///
/// # Errors
///
/// `BadRequest` for a method that is not announced or needs the terminal, `AgentUnavailable` otherwise.
pub async fn authenticate(
    State(state): State<AppState>,
    Json(req): Json<AuthenticateRequest>,
) -> Result<Json<AuthInfo>, HttpError> {
    Ok(Json(catalog(&state)?.authenticate(&req.agent_id, &req.method_id).await?))
}

/// `POST /api/v1/agents/auth/logout`: signs out and returns the new state.
///
/// # Errors
///
/// `Unsupported` for an agent that cannot sign out.
pub async fn logout(
    State(state): State<AppState>,
    Json(req): Json<AgentRef>,
) -> Result<Json<AuthInfo>, HttpError> {
    Ok(Json(catalog(&state)?.logout(&req.agent_id).await?))
}

/// `POST /api/v1/agents/controls`: the controls the agent offers, from a probe session.
///
/// # Errors
///
/// `AgentAuthRequired` when the agent needs a sign-in first.
pub async fn controls(
    State(state): State<AppState>,
    Json(req): Json<AgentRef>,
) -> Result<Json<SessionControls>, HttpError> {
    Ok(Json(catalog(&state)?.controls_of(&req.agent_id).await?))
}
