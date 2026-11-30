//! Script runs of projects. CV-16 fills in the runner and the routes.

use std::sync::Arc;

use dirigent_store::Store;
use dirigent_types::ScriptRun;

use crate::app::AppState;
use crate::hub::EventHub;

/// Runs project scripts and keeps their output. Holds nothing yet.
pub struct ScriptRunner;

impl ScriptRunner {
    /// A runner over the shared store and hub. Nothing runs yet.
    #[must_use]
    pub fn new(_store: Arc<Store>, _hub: Arc<EventHub>) -> Self {
        Self
    }
}

/// The script runs the server still holds, for the bootstrap response. Empty until a runner starts scripts.
#[must_use]
pub fn snapshot(_state: &AppState) -> Vec<ScriptRun> {
    Vec::new()
}

/// The script routes. None yet.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
}
