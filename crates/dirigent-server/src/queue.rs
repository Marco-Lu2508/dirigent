//! The session queue: prompts waiting for a busy session. CV-12 fills in the store calls, the routes and the hook.

use std::sync::Arc;

use dirigent_types::SessionId;

use crate::app::AppState;
use crate::error::HttpError;
use crate::hooks::{NoopHook, SessionHook};

/// Checks a direct prompt against the queue (a queue with pending items may hold it back). Nothing to check yet.
///
/// # Errors
///
/// Nothing yet; CV-12 answers `Conflict` when a direct prompt must wait behind the queue.
pub fn gate_direct_prompt(_state: &AppState, _id: &SessionId) -> Result<(), HttpError> {
    Ok(())
}

/// The queue routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}

/// The queue hook. No-op until CV-12.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(NoopHook)
}
