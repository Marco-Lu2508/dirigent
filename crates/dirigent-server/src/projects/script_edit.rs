//! Script save and delete routes of projects. Limits: name 1 to 60 characters, command 1 to 8192 characters without NUL.

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{ErrorCode, ScriptRef, ScriptSaveRequest};
use dirigent_protocol::routes;
use dirigent_store::scripts::ScriptDraft;
use dirigent_types::ProjectInfo;

use super::{load, publish_upserted, store_error};
use crate::app::AppState;
use crate::error::HttpError;

/// Longest script name, in characters.
const MAX_SCRIPT_NAME: usize = 60;
/// Longest command, in characters.
const MAX_COMMAND: usize = 8192;

fn bad(message: &str) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// Checks a script name and command against the limits of the spec.
///
/// # Errors
///
/// Returns `BadRequest` for an empty or too long name, or an empty, too long or NUL-containing command.
pub fn check_script(name: &str, command: &str) -> Result<(), HttpError> {
    let name_len = name.chars().count();
    if !(1..=MAX_SCRIPT_NAME).contains(&name_len) {
        return Err(bad("script name must be 1 to 60 characters"));
    }
    let command_len = command.chars().count();
    if !(1..=MAX_COMMAND).contains(&command_len) {
        return Err(bad("script command must be 1 to 8192 characters"));
    }
    if command.contains('\0') {
        return Err(bad("script command must not contain NUL"));
    }
    Ok(())
}

/// Creates or changes a script. An update keeps the script's position in lists.
async fn save(
    State(state): State<AppState>,
    Json(req): Json<ScriptSaveRequest>,
) -> Result<Json<ProjectInfo>, HttpError> {
    check_script(&req.name, &req.command)?;
    load(&state, &req.project_id)?;
    let sort_order = match &req.script_id {
        Some(id) => match state.store.get_script(id).map_err(store_error)? {
            Some((owner, existing)) if owner == req.project_id => existing.sort_order,
            _ => return Err(HttpError::new(ErrorCode::NotFound, "script not found")),
        },
        None => 0,
    };
    let draft =
        ScriptDraft { id: req.script_id, kind: req.kind, name: req.name, command: req.command, sort_order };
    let project = state.store.save_script(&req.project_id, &draft).map_err(store_error)?;
    publish_upserted(&state, project.clone());
    Ok(Json(project))
}

/// Deletes a script of a project. The project's other scripts stay.
async fn delete(
    State(state): State<AppState>,
    Json(req): Json<ScriptRef>,
) -> Result<Json<ProjectInfo>, HttpError> {
    match state.store.get_script(&req.script_id).map_err(store_error)? {
        Some((owner, _)) if owner == req.project_id => {}
        _ => return Err(HttpError::new(ErrorCode::NotFound, "script not found")),
    }
    state.store.delete_script(&req.script_id).map_err(store_error)?;
    let project = load(&state, &req.project_id)?;
    publish_upserted(&state, project.clone());
    Ok(Json(project))
}

/// The script save and delete routes.
pub(super) fn router() -> axum::Router<AppState> {
    axum::Router::new().route(routes::SCRIPT_SAVE, post(save)).route(routes::SCRIPT_DELETE, post(delete))
}

#[cfg(test)]
mod tests {
    use super::check_script;

    #[test]
    fn limits_hold_at_the_edges() {
        assert!(check_script("run", "echo hi").is_ok());
        assert!(check_script(&"n".repeat(60), "x").is_ok());
        assert!(check_script(&"n".repeat(61), "x").is_err());
        assert!(check_script("", "x").is_err());
        assert!(check_script("run", "").is_err());
        assert!(check_script("run", &"c".repeat(8192)).is_ok());
        assert!(check_script("run", &"c".repeat(8193)).is_err());
        assert!(check_script("run", "a\0b").is_err());
    }
}
