//! Script run routes: start a saved script, stop a run and read a run's output. The command always comes from the store,
//! never from the request body.

use std::path::Path;

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{
    Ack, ErrorCode, ScriptOutputRequest, ScriptOutputResponse, ScriptRef, ScriptRunRef,
};
use dirigent_protocol::routes;
use dirigent_types::ScriptRun;

use crate::app::AppState;
use crate::error::HttpError;
use crate::projects::{load, store_error};

/// Starts the saved script `script_id` of `project_id` and answers the run. When the project's sandbox is on, the run
/// executes inside its container; otherwise it runs on the host.
async fn run(
    State(state): State<AppState>,
    Json(req): Json<ScriptRef>,
) -> Result<Json<ScriptRun>, HttpError> {
    let project = load(&state, &req.project_id)?;
    let script = match state.store.get_script(&req.script_id).map_err(store_error)? {
        Some((owner, script)) if owner == req.project_id => script,
        _ => return Err(HttpError::new(ErrorCode::NotFound, "script not found")),
    };
    let container = match &state.sandbox {
        Some(hub) if hub.enabled() => {
            let runtime = hub.runtime().map_err(|_| HttpError::internal())?;
            let name = runtime.ensure(Path::new(&project.path)).await.map_err(|_| HttpError::internal())?;
            Some(name)
        }
        _ => None,
    };
    let started = state.scripts.start(&project, &script, container.as_deref())?;
    Ok(Json(started))
}

/// Stops a run: SIGTERM to its process group, SIGKILL after three seconds.
async fn stop(State(state): State<AppState>, Json(req): Json<ScriptRunRef>) -> Result<Json<Ack>, HttpError> {
    state.scripts.stop(&req.run_id)?;
    Ok(Json(Ack::OK))
}

/// Output of a run from `since` on.
async fn output(
    State(state): State<AppState>,
    Json(req): Json<ScriptOutputRequest>,
) -> Result<Json<ScriptOutputResponse>, HttpError> {
    Ok(Json(state.scripts.output(&req.run_id, req.since)?))
}

/// The script run routes.
pub(super) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::SCRIPT_RUN, post(run))
        .route(routes::SCRIPT_STOP, post(stop))
        .route(routes::SCRIPT_OUTPUT, post(output))
}
