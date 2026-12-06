//! Script runs of projects: the runner, its supervisor and output buffer, and the script routes.

mod output;
mod pump;
mod routes;
mod runner;
mod terminal_bridge;

pub use runner::ScriptRunner;

use dirigent_types::ScriptRun;

use crate::app::AppState;

/// The script runs the server still holds, for the bootstrap response: running ones and the last ended ones of each
/// project.
#[must_use]
pub fn snapshot(state: &AppState) -> Vec<ScriptRun> {
    state.scripts.runs()
}

/// The script routes: save, delete, run, stop and output.
pub(crate) fn router() -> axum::Router<AppState> {
    routes::router()
}
