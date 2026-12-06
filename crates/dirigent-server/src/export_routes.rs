//! Export routes: `POST sessions/export` asks the driver for a document and returns a single-use download URL;
//! `GET exports/{token}` redeems the token and returns the file.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_drivers::{DriverError, SessionCommand};
use dirigent_history::export::render_markdown;
use dirigent_protocol::api::{ErrorCode, ExportRequest, ExportResponse};
use dirigent_protocol::routes;
use dirigent_types::{ExportFormat, SessionId, Transcript};
use tokio::sync::oneshot;

use crate::app::AppState;
use crate::error::HttpError;
use crate::exports::ExportError;
use crate::sessions::now_ms;

/// `POST /api/v1/sessions/export`: exports the session and stores the document behind a single-use token.
///
/// Markdown is rendered here from the stored transcript and never reaches the driver. HTML and JSONL are asked
/// from the live driver.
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
    let bytes = match format {
        ExportFormat::Markdown => markdown_bytes(&state, &session_id).await?,
        ExportFormat::Html | ExportFormat::Jsonl => export_bytes(&state, &session_id, format).await?,
    };
    let ext = match format {
        ExportFormat::Html => "html",
        ExportFormat::Jsonl => "jsonl",
        ExportFormat::Markdown => "md",
    };
    let token = state.exports.store(session_id.as_str(), ext, now_ms(), &bytes).map_err(export_error)?;
    Ok(Json(ExportResponse { url: dirigent_protocol::routes::export_path(&token) }))
}

/// Renders the stored transcript of a session as Markdown, titled with the session title.
async fn markdown_bytes(state: &AppState, id: &SessionId) -> Result<Vec<u8>, HttpError> {
    let view = state.sessions.transcript(id).await?;
    let mut transcript = Transcript::new();
    transcript.items = view.items;
    Ok(render_markdown(&view.session.title, &transcript).into_bytes())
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
    let file = state
        .exports
        .redeem_file(&token)
        .map_err(export_error)?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "export not found"))?;
    let mut response = Response::new(Body::from(file.bytes));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(file.content_type));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if std::path::Path::new(&file.file_name).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
        // The name is digits plus ".md" (see `ExportStore::store`), so the header value is always valid ASCII.
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", file.file_name)) {
            response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
        }
    }
    Ok(response)
}

/// The export routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::SESSION_EXPORT, post(export)).route(routes::EXPORT_DOWNLOAD, get(download))
}
