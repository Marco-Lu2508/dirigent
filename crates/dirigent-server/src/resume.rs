//! Resuming a stored session whose agent process is gone. CV-25 starts the driver again here.
//! Until then only sessions that are live in this process can be used.

use dirigent_protocol::api::ErrorCode;
use dirigent_types::SessionId;

use crate::app::AppState;
use crate::error::HttpError;

/// Makes sure the session has a driver in this process.
///
/// # Errors
///
/// `NotFound` when the session is not live here (P0 behaviour until CV-25 resumes stored sessions).
pub fn ensure_live(state: &AppState, id: &SessionId) -> Result<(), HttpError> {
    if state.sessions.is_live(id) {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::NotFound, "session not found"))
    }
}

/// The resume routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
