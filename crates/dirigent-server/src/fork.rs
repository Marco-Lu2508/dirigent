//! Forked sessions. CV-22 stores the replayed context of a fork and hands it to the first prompt; until then no
//! session has pending context.

use dirigent_types::SessionId;

use crate::app::AppState;

/// The hidden context a fork still owes its next prompt, taken for the prompt about to be sent.
#[must_use]
pub fn take_pending_context(_state: &AppState, _id: &SessionId) -> Option<String> {
    None
}

/// Marks the pending context of a session as delivered, after the prompt carrying it was accepted.
pub fn context_delivered(_state: &AppState, _id: &SessionId) {}

/// The fork routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
