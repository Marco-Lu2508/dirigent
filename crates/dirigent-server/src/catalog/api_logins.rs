//! Terminal sign-in routes: start, input, cancel and status. Input text is never logged.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::{Ack, ErrorCode, LoginInputRequest, LoginRef, LoginStartRequest, LoginStatus};
use dirigent_protocol::routes;

use crate::app::AppState;
use crate::error::HttpError;

/// The routes of this module.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::LOGIN_START, post(start))
        .route(routes::LOGIN_INPUT, post(input))
        .route(routes::LOGIN_CANCEL, post(cancel))
        .route(routes::LOGIN_STATUS, post(status))
}

fn catalog(state: &AppState) -> Result<&std::sync::Arc<super::CatalogService>, HttpError> {
    state
        .catalog
        .as_ref()
        .ok_or_else(|| HttpError::new(ErrorCode::Unsupported, "this server has no agent catalog"))
}

/// `POST /api/v1/logins/start`: runs a terminal sign-in; its output arrives as catalog events.
///
/// # Errors
///
/// `BadRequest` for an option that does not run in a terminal (a `tui` option answers "needs the terminal").
pub async fn start(
    State(state): State<AppState>,
    Json(req): Json<LoginStartRequest>,
) -> Result<Json<LoginRef>, HttpError> {
    let login_id = catalog(&state)?.login_start(req).await?;
    Ok(Json(LoginRef { login_id }))
}

/// `POST /api/v1/logins/input`: types one line into the sign-in. The text is not logged.
///
/// # Errors
///
/// `NotFound` for an unknown sign-in, `Conflict` once it has ended.
pub async fn input(
    State(state): State<AppState>,
    Json(req): Json<LoginInputRequest>,
) -> Result<Json<Ack>, HttpError> {
    catalog(&state)?.login_input(&req.login_id, &req.text).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/logins/cancel`: ends the sign-in.
///
/// # Errors
///
/// `NotFound` for an unknown sign-in.
pub async fn cancel(
    State(state): State<AppState>,
    Json(req): Json<LoginRef>,
) -> Result<Json<Ack>, HttpError> {
    catalog(&state)?.login_cancel(&req.login_id).await?;
    Ok(Json(Ack::OK))
}

/// `POST /api/v1/logins/status`: whether the sign-in runs, how it ended, and the end of its output.
///
/// # Errors
///
/// `NotFound` for an unknown sign-in.
pub async fn status(
    State(state): State<AppState>,
    Json(req): Json<LoginRef>,
) -> Result<Json<LoginStatus>, HttpError> {
    Ok(Json(catalog(&state)?.login_status(&req.login_id)?))
}
