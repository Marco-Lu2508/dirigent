//! Context usage and cost of a session. CV-19 fills in the hook.

use std::sync::Arc;

use crate::app::AppState;
use crate::hooks::{NoopHook, SessionHook};

/// The usage hook. No-op until CV-19.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(NoopHook)
}

/// The usage routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
