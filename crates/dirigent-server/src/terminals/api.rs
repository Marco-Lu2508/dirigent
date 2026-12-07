//! REST handlers of the terminal service. Every route runs behind `guard::require_session` (cookie, Origin, CSRF on
//! POST). DELETE is not covered by the guard, so the close handler checks the CSRF header itself.

use std::path::PathBuf;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_protocol::api::{ApiError, ErrorCode, TermExtract, TermInput, TerminalCreate};
use dirigent_store::AuthSession;
use dirigent_term::emulator::GridPoint;
use dirigent_term::limits::MAX_INPUT_BYTES;
use dirigent_types::{
    AttachExcerpt, ProjectId, SessionId, TermSize, TermSnapshot, TerminalEvent, TerminalId, TerminalInfo,
};

use super::{Owner, PendingAttachment, build_excerpt, check_csrf, map_err, program, spawn_forwarder};
use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::blocking;

/// Largest terminal size per side, in cells.
const MAX_DIM: u16 = 500;

/// `GET /api/v1/terminals`: the terminals the caller created.
pub(crate) async fn list(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
) -> Json<Vec<TerminalInfo>> {
    let infos = state
        .terminals
        .owned_by(&auth.token_hash)
        .into_iter()
        .filter_map(|(id, session)| state.terminals.manager().info(&session, &id).ok())
        .collect();
    Json(infos)
}

/// `POST /api/v1/terminals`: starts a terminal for a chat session, optionally in a project folder.
pub(crate) async fn create(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    Json(body): Json<TerminalCreate>,
) -> Result<Json<TerminalInfo>, HttpError> {
    let store = state.store.clone();
    let session_id = body.session.clone();
    let session = blocking(move || store.get_session(&session_id))
        .await?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "session not found"))?;

    // A project is a registered folder. A session bound to a project may only open that project's folder.
    let root = match &body.project {
        Some(project) => {
            let store = state.store.clone();
            let project_id: ProjectId = project.clone();
            let info = blocking(move || store.get_project(&project_id))
                .await?
                .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "project not found"))?;
            if session.project_id.as_ref().is_some_and(|bound| bound != project) {
                return Err(HttpError::new(ErrorCode::NotFound, "project not found"));
            }
            PathBuf::from(info.path)
        }
        None => PathBuf::from(&session.cwd),
    };
    let cwd_rel = PathBuf::from(body.cwd.unwrap_or_default());

    let settings_shell = state.settings.get().terminal.shell.clone();
    let shell = body.shell.as_deref().or(settings_shell.as_deref());
    let (program, args) = if body.sandbox {
        let hub = state
            .sandbox
            .as_ref()
            .ok_or_else(|| HttpError::new(ErrorCode::Forbidden, "sandbox is not available"))?;
        let runtime = hub.runtime().map_err(|_| HttpError::internal())?;
        let container = runtime.ensure(&root).await.map_err(|_| HttpError::internal())?;
        program::sandbox_shell(&container, shell.unwrap_or("/bin/sh")).map_err(map_err)?
    } else {
        program::host_shell(shell).map_err(map_err)?
    };

    let req = dirigent_term::manager::CreateRequest {
        session: body.session.clone(),
        project: body.project.clone(),
        root,
        cwd_rel,
        program,
        args,
        sandbox: body.sandbox,
        title: session.title.clone(),
        size: None,
    };
    let info = state.terminals.manager().create(req).map_err(map_err)?;
    state
        .terminals
        .remember(info.id.clone(), Owner { token: auth.token_hash.clone(), session: body.session.clone() });
    state.terminals.publish(TerminalEvent::Created(info.clone()));
    spawn_forwarder(&state.terminals, body.session, &info.id);
    Ok(Json(info))
}

/// `GET /api/v1/terminals/{id}`: metadata of one owned terminal. Foreign and unknown ids both answer 404.
pub(crate) async fn get(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    Path(id): Path<String>,
) -> Result<Json<TerminalInfo>, HttpError> {
    let (id, session) = owned(&state, &auth, &id)?;
    state.terminals.manager().info(&session, &id).map(Json).map_err(map_err)
}

/// `DELETE /api/v1/terminals/{id}`: closes the terminal and stops its process. Needs the CSRF header.
pub(crate) async fn close(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, HttpError> {
    check_csrf(&headers, &auth)?;
    let (id, session) = owned(&state, &auth, &id)?;
    state.terminals.manager().close(&session, &id).await.map_err(map_err)?;
    state.terminals.forget(&id);
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /api/v1/terminals/{id}/input`: bytes typed into the terminal. Over 64 KiB decoded answers 413 before the
/// bytes reach the manager.
pub(crate) async fn input(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    Path(id): Path<String>,
    Json(body): Json<TermInput>,
) -> Result<Response, HttpError> {
    let (id, session) = owned(&state, &auth, &id)?;
    let data = STANDARD
        .decode(body.data_b64.as_bytes())
        .map_err(|_| HttpError::new(ErrorCode::BadRequest, "input is not valid base64"))?;
    if data.len() > MAX_INPUT_BYTES {
        let body =
            ApiError { code: ErrorCode::BadRequest, message: "input is larger than 64 KiB".to_owned() };
        return Ok((StatusCode::PAYLOAD_TOO_LARGE, Json(body)).into_response());
    }
    state.terminals.manager().write(&session, &id, &data).await.map_err(map_err)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /api/v1/terminals/{id}/resize`: both sides must be 1 to 500 cells.
pub(crate) async fn resize(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    Path(id): Path<String>,
    Json(size): Json<TermSize>,
) -> Result<Response, HttpError> {
    if !(1..=MAX_DIM).contains(&size.cols) || !(1..=MAX_DIM).contains(&size.rows) {
        return Err(HttpError::new(ErrorCode::BadRequest, "terminal size must be 1 to 500 cells per side"));
    }
    let (id, session) = owned(&state, &auth, &id)?;
    state.terminals.manager().resize(&session, &id, size).await.map_err(map_err)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `GET /api/v1/terminals/{id}/snapshot`: the visible screen at the current sequence number.
pub(crate) async fn snapshot(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    Path(id): Path<String>,
) -> Result<Json<TermSnapshot>, HttpError> {
    // Read access: a script terminal may be read by any paired client (`lookup_read`).
    let id = TerminalId::new(id);
    let session = state.terminals.lookup_read(&auth.token_hash, &id).map_err(map_err)?;
    state.terminals.manager().snapshot(&session, &id).await.map(Json).map_err(map_err)
}

/// `POST /api/v1/terminals/{id}/extract`: takes the text of a range of the screen and stores it as the pending
/// attachment of the terminal's session. The text is redacted and capped at 64 KiB by [`build_excerpt`].
pub(crate) async fn extract(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    Path(id): Path<String>,
    Json(body): Json<TermExtract>,
) -> Result<Json<AttachExcerpt>, HttpError> {
    let (id, session) = owned(&state, &auth, &id)?;
    let from = GridPoint { row: body.from.row, col: body.from.col };
    // The protocol's `to` is inclusive; `text_range` takes an exclusive end column.
    let to = GridPoint { row: body.to.row, col: body.to.col.saturating_add(1) };
    let manager = state.terminals.manager();
    let title = manager.info(&session, &id).map_err(map_err)?.title;
    let raw = manager.extract_text(&session, &id, from, to).await.map_err(map_err)?;
    let excerpt = build_excerpt(id.clone(), &raw);
    state.terminals.set_pending(
        session,
        PendingAttachment { token: auth.token_hash.clone(), title, excerpt: excerpt.clone() },
    );
    Ok(Json(excerpt))
}

/// `DELETE /api/v1/sessions/{session}/pending-attachments`: clears the pending attachment of a session. Only the
/// client that stored it may clear it; another client gets 404. Needs the CSRF header.
pub(crate) async fn clear_attachment(
    State(state): State<AppState>,
    axum::Extension(auth): axum::Extension<AuthSession>,
    headers: HeaderMap,
    Path(session): Path<String>,
) -> Result<Response, HttpError> {
    check_csrf(&headers, &auth)?;
    let session = SessionId::new(session);
    state
        .terminals
        .clear_for(&auth.token_hash, &session)
        .map_err(|_| HttpError::new(ErrorCode::NotFound, "session not found"))?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Parses the path id and checks the caller owns it. Returns the id and the chat session of the terminal.
fn owned(
    state: &AppState,
    auth: &AuthSession,
    raw: &str,
) -> Result<(TerminalId, dirigent_types::SessionId), HttpError> {
    let id = TerminalId::new(raw);
    let session = state.terminals.lookup(&auth.token_hash, &id).map_err(map_err)?;
    Ok((id, session))
}
