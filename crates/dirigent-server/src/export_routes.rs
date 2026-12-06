//! Export routes: `POST sessions/export` asks the driver for a document and returns a single-use download URL;
//! `GET exports/{token}` redeems the token and returns the file.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_drivers::{DriverError, SessionCommand};
use dirigent_protocol::api::{ErrorCode, ExportRequest, ExportResponse};
use dirigent_protocol::routes;
use dirigent_types::{ExportFormat, SessionId};
use tokio::sync::oneshot;

use crate::app::AppState;
use crate::error::HttpError;
use crate::exports::ExportError;
use crate::sessions::now_ms;

/// `POST /api/v1/sessions/export`: exports the session through its driver and stores the document.
///
/// # Errors
///
/// `NotFound` for an unknown session, `Unsupported` when the agent cannot export, `Conflict` while it starts,
/// `BadRequest` when the document is too large.
pub async fn export(
    State(state): State<AppState>,
    Json(req): Json<ExportRequest>,
) -> Result<Json<ExportResponse>, HttpError> {
    let ExportRequest { session_id, format } = req;
    let bytes = export_bytes(&state, &session_id, format).await?;
    let ext = match format {
        ExportFormat::Html => "html",
        ExportFormat::Jsonl => "jsonl",
        ExportFormat::Markdown => "md",
    };
    let token = state.exports.store(session_id.as_str(), ext, now_ms(), &bytes).map_err(export_error)?;
    Ok(Json(ExportResponse { url: dirigent_protocol::routes::export_path(&token) }))
}

/// Asks the live driver for the export document.
async fn export_bytes(state: &AppState, id: &SessionId, format: ExportFormat) -> Result<Vec<u8>, HttpError> {
    crate::resume::ensure_live(state, id).await?;
    let (commands, _caps) = state
        .sessions
        .live_commands(id)
        .ok_or_else(|| HttpError::new(ErrorCode::Conflict, "session is still starting"))?;
    let (reply, answer) = oneshot::channel();
    commands
        .send(SessionCommand::Export { format, reply })
        .await
        .map_err(|_| HttpError::new(ErrorCode::NotFound, "session is closed"))?;
    match answer.await {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(DriverError::Closed)) | Err(_) => {
            Err(HttpError::new(ErrorCode::NotFound, "session is closed"))
        }
        Ok(Err(err)) => Err(crate::passthrough::contract_error(&err)),
    }
}

/// Maps export store failures: an oversized document is invalid input, the rest is an internal failure.
fn export_error(err: ExportError) -> HttpError {
    match err {
        ExportError::TooLarge => HttpError::new(ErrorCode::BadRequest, "the export is larger than 64 MiB"),
        ExportError::Io(io) => {
            tracing::error!(error = %io, "could not store the export");
            HttpError::new(ErrorCode::Internal, "could not store the export")
        }
    }
}

/// `GET /api/v1/exports/{token}`: redeems a single-use token and returns the export file.
///
/// # Errors
///
/// `NotFound` for an unknown, expired or already used token.
pub async fn download(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Response, HttpError> {
    let bytes = state
        .exports
        .redeem(&token)
        .map_err(export_error)?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "export not found"))?;
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// The export routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::SESSION_EXPORT, post(export)).route(routes::EXPORT_DOWNLOAD, get(download))
}
