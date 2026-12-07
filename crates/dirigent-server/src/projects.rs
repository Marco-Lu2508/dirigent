//! Projects: folders with scripts that sessions can belong to. Routes add, update and remove projects; script edits
//! live in [`script_edit`].

mod paths;
mod script_edit;

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{Ack, ErrorCode, ProjectAddRequest, ProjectRef, ProjectUpdateRequest};
use dirigent_protocol::routes;
use dirigent_store::StoreError;
use dirigent_store::projects::{NewProject, ProjectPatch};
use dirigent_types::{AgentId, GlobalEvent, ProjectId, ProjectInfo};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::now_ms;

pub(crate) use paths::{check_name, resolve_folder};

/// Maps a store error to a route error: a conflict is 409 and a missing row is 404, the rest is internal.
pub(crate) fn store_error(err: StoreError) -> HttpError {
    match err {
        StoreError::Conflict(message) => HttpError::new(ErrorCode::Conflict, message),
        StoreError::NotFound(_) => HttpError::new(ErrorCode::NotFound, "not found"),
        other => HttpError::from(other),
    }
}

/// Every registered project, for the bootstrap response.
#[must_use]
pub fn snapshot(state: &AppState) -> Vec<ProjectInfo> {
    state.store.list_projects().unwrap_or_else(|err| {
        tracing::error!(error = %err, "could not list projects");
        Vec::new()
    })
}

/// Publishes the current state of a project.
pub(crate) fn publish_upserted(state: &AppState, project: ProjectInfo) {
    state.hub.publish_global(GlobalEvent::ProjectUpserted(project));
}

/// Loads a project with its scripts, or answers 404.
pub(crate) fn load(state: &AppState, id: &ProjectId) -> Result<ProjectInfo, HttpError> {
    state
        .store
        .get_project(id)
        .map_err(store_error)?
        .ok_or_else(|| HttpError::new(ErrorCode::NotFound, "project not found"))
}

/// Registers a folder as a project. The name defaults to the folder name.
async fn add(
    State(state): State<AppState>,
    Json(req): Json<ProjectAddRequest>,
) -> Result<Json<ProjectInfo>, HttpError> {
    let roots = state.settings.get().general.project_roots.clone();
    let folder = paths::resolve_folder(&req.path, &roots)?;
    let name = req.name.unwrap_or(folder.default_name);
    check_name(&name)?;
    let new = NewProject { path: folder.path, name, color: None, default_agent: None, sort_order: 0 };
    let project = state.store.add_project(&new, now_ms()).map_err(store_error)?;
    let project = load(&state, &project.id)?;
    crate::files::register_project(&state, &project.id, &project.path);
    crate::files::roots::index_project(&state, project.id.as_str());
    publish_upserted(&state, project.clone());
    Ok(Json(project))
}

/// Changes a project. An empty colour or default agent clears it; an absent field keeps it.
async fn update(
    State(state): State<AppState>,
    Json(req): Json<ProjectUpdateRequest>,
) -> Result<Json<ProjectInfo>, HttpError> {
    if let Some(name) = &req.name {
        check_name(name)?;
    }
    let patch = ProjectPatch {
        name: req.name,
        color: req.color.map(|c| if c.is_empty() { None } else { Some(c) }),
        default_agent: req.default_agent.map(|a| if a.is_empty() { None } else { Some(AgentId::new(a)) }),
        sort_order: req.sort_order,
    };
    let project = state.store.update_project(&req.project_id, &patch, now_ms()).map_err(store_error)?;
    publish_upserted(&state, project.clone());
    Ok(Json(project))
}

/// Removes a project: stops its runs, clears the project of its sessions and publishes `ProjectRemoved`. The folder
/// on disk is left alone.
async fn remove(State(state): State<AppState>, Json(req): Json<ProjectRef>) -> Result<Json<Ack>, HttpError> {
    load(&state, &req.project_id)?;
    state.scripts.stop_project(&req.project_id);
    state.store.clear_project_links(&req.project_id).map_err(store_error)?;
    state.store.remove_project(&req.project_id).map_err(store_error)?;
    crate::files::forget_project(&state, &req.project_id);
    crate::files::roots::unindex_project(&state, req.project_id.as_str());
    state.hub.publish_global(GlobalEvent::ProjectRemoved { id: req.project_id });
    Ok(Json(Ack::OK))
}

/// The project routes.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::PROJECT_ADD, post(add))
        .route(routes::PROJECT_UPDATE, post(update))
        .route(routes::PROJECT_REMOVE, post(remove))
        .merge(script_edit::router())
}
