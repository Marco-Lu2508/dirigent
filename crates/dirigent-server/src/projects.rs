//! Projects: folders with scripts that sessions can belong to. CV-15 fills in the store calls and the routes.

use dirigent_types::ProjectInfo;

use crate::app::AppState;

/// Every registered project, for the bootstrap response. Empty until projects exist.
#[must_use]
pub fn snapshot(_state: &AppState) -> Vec<ProjectInfo> {
    Vec::new()
}

/// The project routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
