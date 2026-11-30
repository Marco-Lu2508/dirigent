//! Attachments of prompts. CV-13 fills in the upload, resolve and garbage-collection bodies; until then a prompt
//! with attachments is refused.

use dirigent_protocol::api::ErrorCode;
use dirigent_types::{AgentCapabilities, AttachmentId, PromptAttachment, SessionId};

use crate::app::AppState;
use crate::error::HttpError;

/// Resolves the attachment ids of a prompt into their bytes, checked against what the agent accepts.
///
/// # Errors
///
/// `Unsupported` (422) for any attachment: resolving is not implemented yet.
pub fn resolve(
    _state: &AppState,
    ids: &[AttachmentId],
    _caps: &AgentCapabilities,
) -> Result<Vec<PromptAttachment>, HttpError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Err(HttpError::new(ErrorCode::Unsupported, "attachments are not supported yet"))
}

/// Records that the attachments were sent with a prompt of the session. Idempotent.
///
/// # Errors
///
/// Nothing yet; CV-13 returns `Internal` on store failures.
pub fn link_to_session(_state: &AppState, _id: &SessionId, _ids: &[AttachmentId]) -> Result<(), HttpError> {
    Ok(())
}

/// Removes the files of attachments whose hashes no row references any more.
pub fn remove_files(_state: &AppState, _hashes: Vec<String>) {}

/// Starts the background garbage collection of attachments. Called once when the router is built.
pub fn spawn_background(_state: &AppState) {}

/// The attachment routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
