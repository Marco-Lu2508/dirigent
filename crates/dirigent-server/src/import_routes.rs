//! Import route (P2 chat extras, CX7): `POST sessions/import` reads one posted session envelope and creates a
//! read-only session from it.
//!
//! The new session has origin `imported`, the state `Closed` and no real agent id. [`crate::resume::ensure_live`]
//! refuses origin `imported`, so the session never starts an agent, never receives a prompt and is never resumed.
//! The route sits in the guarded group in `app.rs`: the session cookie, Origin and CSRF checks apply to the POST.
//! Nothing in the file is executed or fetched; the bytes only go through the strict envelope reader.

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::routing::post;
use dirigent_history::export::envelope::Envelope;
use dirigent_history::export::import::read_import;
use dirigent_protocol::api::{ErrorCode, ImportResult};
use dirigent_protocol::routes;
use dirigent_store::{Store, StoreError};
use dirigent_types::{AgentId, ImportError, SessionEventKind, SessionId, SessionInfo, SessionState};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::{blocking, now_ms};

/// Agent id of an imported session. No driver is registered under it, so nothing can start it.
pub(crate) const IMPORT_AGENT_ID: &str = "imported";

/// Body limit of the upload route: the envelope cap (64 MiB) plus room for the multipart framing.
const BODY_LIMIT: usize = 65 * 1024 * 1024;

/// Builds a 400 response with a message that is safe to show.
fn bad_request(message: impl Into<String>) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// Maps an intake error to 400. Its message names the lossy format or the size or shape problem.
fn import_error(err: &ImportError) -> HttpError {
    bad_request(err.to_string())
}

/// Reads the `file` field of the upload, stopping as soon as it passes the envelope cap.
///
/// Returns the client's file name and the bytes. A missing field, a malformed body or an oversize file is 400.
async fn read_file(multipart: &mut Multipart) -> Result<(String, Vec<u8>), HttpError> {
    while let Some(mut field) = multipart.next_field().await.map_err(|_| bad_request("malformed upload"))? {
        if field.name() != Some("file") {
            continue;
        }
        let name = field.file_name().unwrap_or_default().to_owned();
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(|_| bad_request("malformed upload"))? {
            let total = u64::try_from(bytes.len().saturating_add(chunk.len())).unwrap_or(u64::MAX);
            if total > dirigent_history::export::envelope::MAX_ENVELOPE_BYTES {
                return Err(import_error(&ImportError::TooLarge));
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok((name, bytes));
    }
    Err(bad_request("the upload has no `file` field"))
}

/// Writes the envelope as a new read-only session and returns its id.
///
/// The row is inserted in state `Closed`, marked origin `imported`, and the transcript is appended with
/// [`Store::append_events`] (one `ItemAdded` per item, in order). The natives are not stored.
fn create_imported(store: &Store, envelope: Envelope) -> Result<SessionId, StoreError> {
    let id = SessionId::new(uuid::Uuid::now_v7().to_string());
    let now = now_ms();
    let info = SessionInfo {
        id: id.clone(),
        agent_id: AgentId::new(IMPORT_AGENT_ID),
        title: envelope.title,
        cwd: String::new(),
        state: SessionState::Closed,
        created_at_ms: now,
        updated_at_ms: now,
        project_id: None,
        archived_at_ms: None,
        forked_from: None,
        activity: None,
        agent_session_id: None,
        profile: None,
    };
    store.insert_session(&info)?;
    store.set_session_origin(&id, None, "imported")?;
    let events: Vec<SessionEventKind> =
        envelope.transcript.items.into_iter().map(SessionEventKind::ItemAdded).collect();
    store.append_events(&id, &events)?;
    Ok(id)
}

/// `POST sessions/import`: reads one multipart `file` field and answers the id of the new read-only session.
///
/// # Errors
///
/// `BadRequest` for a missing or malformed upload, an oversize file, a lossy format (Markdown or HTML) or an
/// envelope that does not read; `Internal` if the store cannot be written.
async fn import(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<ImportResult>, HttpError> {
    let (file_name, bytes) = read_file(&mut multipart).await?;
    let envelope = read_import(&file_name, &bytes).map_err(|err| import_error(&err))?;
    let store = Arc::clone(&state.store);
    let session_id = blocking(move || create_imported(&store, envelope)).await?;
    Ok(Json(ImportResult { session_id }))
}

/// The import route. Merged into the guarded router by [`crate::app::build_app`].
pub(crate) fn router() -> Router<AppState> {
    Router::new().route(routes::SESSION_IMPORT, post(import).layer(DefaultBodyLimit::max(BODY_LIMIT)))
}
