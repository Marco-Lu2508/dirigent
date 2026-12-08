//! Routes of the scaffold service (P5, PFP5): list the bundled templates and create a project from one. Both routes
//! sit in the guarded router, so the existing session check applies.

use std::path::{Path, PathBuf};

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use dirigent_protocol::api::ErrorCode;
use dirigent_scaffold::ScaffoldError;
use dirigent_types::platform::ScaffoldTemplate;
use serde::{Deserialize, Serialize};

use crate::app::AppState;
use crate::error::HttpError;

/// Body of `POST /api/v1/scaffold`.
#[derive(Debug, Deserialize)]
struct CreateBody {
    /// Template identifier, for example `web-static`.
    template: String,
    /// New project directory name, `[a-z0-9-]{1,64}`.
    name: String,
    /// Parent directory, relative to the workspace root.
    parent_dir: String,
}

/// Response of `POST /api/v1/scaffold`.
#[derive(Debug, Serialize)]
struct CreatedBody {
    /// Canonical path of the new project directory.
    path: String,
}

/// The bundled template root: `DIRIGENT_TEMPLATES_DIR` when set, else the repository's `templates/` directory,
/// else the container install path `/usr/local/share/dirigent/templates`.
fn templates_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("DIRIGENT_TEMPLATES_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    if repo.is_dir() {
        return repo;
    }
    PathBuf::from("/usr/local/share/dirigent/templates")
}

/// Maps a scaffold error to an HTTP error. Messages come from [`ScaffoldError`] and never contain file contents.
fn map_error(err: &ScaffoldError) -> HttpError {
    match err {
        ScaffoldError::InvalidName | ScaffoldError::UnknownTemplate => {
            HttpError::new(ErrorCode::BadRequest, err.to_string())
        }
        ScaffoldError::Symlink | ScaffoldError::OutsideWorkspace => {
            HttpError::new(ErrorCode::Forbidden, err.to_string())
        }
        ScaffoldError::Exists => HttpError::new(ErrorCode::Conflict, err.to_string()),
        ScaffoldError::Template(_) | ScaffoldError::Io(_) => HttpError::internal(),
    }
}

/// `GET /api/v1/scaffold/templates`: the bundled templates, sorted by identifier.
async fn list() -> Result<Json<Vec<ScaffoldTemplate>>, HttpError> {
    let items = dirigent_scaffold::list_templates(&templates_root()).map_err(|err| map_error(&err))?;
    Ok(Json(items))
}

/// `POST /api/v1/scaffold`: create a project under `parent_dir` inside the workspace root.
async fn create(
    State(state): State<AppState>,
    Json(body): Json<CreateBody>,
) -> Result<Json<CreatedBody>, HttpError> {
    let workspace = state.config.default_cwd.clone();
    let parent = PathBuf::from(&body.parent_dir);
    let path =
        dirigent_scaffold::scaffold(&workspace, &parent, &templates_root(), &body.template, &body.name)
            .map_err(|err| map_error(&err))?;
    Ok(Json(CreatedBody { path: path.display().to_string() }))
}

/// The routes of this service.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(dirigent_protocol::routes::SCAFFOLD_TEMPLATES, get(list))
        .route(dirigent_protocol::routes::SCAFFOLD_CREATE, post(create))
}
