//! Session lifecycle: what happens when a driver starts. CV-15 and CV-25 fill in the bodies.

use dirigent_types::{AgentCapabilities, SessionId};

use crate::app::AppState;

/// Called once a driver has started and its command channel is installed. `caps` and `agent_session_id` are
/// already stored in the live session. Nothing to do yet.
pub fn on_driver_started(
    _state: &AppState,
    _id: &SessionId,
    _caps: AgentCapabilities,
    _agent_session_id: Option<String>,
) {
}

/// The lifecycle routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
