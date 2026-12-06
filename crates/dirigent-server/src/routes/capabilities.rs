//! Routes of the capabilities service (P4). PB0 mounts an empty router; the feature task adds its handlers.

use axum::Router;

use crate::app::AppState;

/// The routes of this service. Empty until the feature task adds handlers.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
}
