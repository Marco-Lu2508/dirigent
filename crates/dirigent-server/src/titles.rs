//! Automatic session titles. CV-14 names a session after its first prompt; until then the hook does nothing.

use std::sync::Arc;

use crate::app::AppState;
use crate::hooks::{NoopHook, SessionHook};

/// The title hook. No-op until CV-14.
pub(crate) fn hook() -> Arc<dyn SessionHook> {
    Arc::new(NoopHook)
}

/// The title routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
