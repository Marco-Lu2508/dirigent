//! Session activity (waiting, finished, failed, unhandled marks). CV-18 fills in the hook and the routes.

use std::sync::Arc;

use crate::app::AppState;
use crate::hooks::{NoopHook, SessionHook};

/// The activity hook. No-op until CV-18.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(NoopHook)
}

/// The activity routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
