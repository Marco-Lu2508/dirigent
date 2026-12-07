//! Server-side file access (P2): the registry of project roots that the files API resolves its `root` against.
//!
//! A project's folder is registered when the project is added and dropped when it is removed, and registered again
//! at start-up for every stored project. The registry holds only canonical roots of projects, so a files request
//! cannot reach a folder that is not a project folder. Errors of `dirigent-files` map to the existing error codes;
//! no message repeats a path.

pub mod converter;
pub mod download;
pub mod headers;
pub mod highlight;
pub mod list;
pub mod markdown;
pub mod office;
pub mod open;
pub mod preview;
pub mod roots;
pub mod save;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dirigent_files::{FilesError, WorkspacePath, WorkspaceRoot};
use dirigent_protocol::api::ErrorCode;
use dirigent_store::Store;
use dirigent_types::{FileVersion, ProjectId};

use crate::app::AppState;
use crate::error::HttpError;

/// Body limit of the files routes: a 10 MiB save plus JSON overhead.
const BODY_LIMIT: usize = 12 * 1024 * 1024;

/// The files routes that act on a body: list, stat, open and save. All are POST and go through the session guard.
pub(crate) fn router() -> axum::Router<AppState> {
    use axum::extract::DefaultBodyLimit;
    use axum::routing::{get, post};
    use dirigent_protocol::routes;
    axum::Router::new()
        .route(routes::FILES_LIST, post(list::handle))
        .route(routes::FILES_STAT, post(open::stat))
        .route(routes::FILES_OPEN, post(open::handle))
        .route(routes::FILES_DOWNLOAD, get(download::handle))
        .route(routes::FILES_PREVIEW, get(preview::handle))
        .route(routes::FILES_MARKDOWN, post(markdown::handle))
        .route(routes::FILES_HIGHLIGHT, post(highlight::handle))
        .route(routes::FILES_SAVE, post(save::handle))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

/// Runs blocking file I/O on the blocking pool. A panicked or cancelled task becomes an internal error.
///
/// # Errors
///
/// [`HttpError::internal`] when the blocking task does not finish; the failure is logged, not returned.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, HttpError>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(|err| {
        tracing::error!(target: "files", error = %err, "blocking file task failed");
        HttpError::internal()
    })
}

/// Parses a client path. A value that is not a valid [`WorkspacePath`] is refused with 400 and logged.
///
/// # Errors
///
/// 400 `BadRequest` with the message of [`http_error`] for [`FilesError::InvalidPath`].
pub(crate) fn client_path(route: &'static str, root: &str, raw: &str) -> Result<WorkspacePath, HttpError> {
    WorkspacePath::new(raw).map_err(|e| refuse(route, root, raw, &FilesError::InvalidPath(e)))
}

/// A JSON error response with an explicit HTTP status. `current` is set only for a 409 save conflict and carries
/// the version on disk, never the contents of the file.
pub(crate) fn json_error(
    status: StatusCode,
    code: ErrorCode,
    message: &str,
    current: Option<&FileVersion>,
) -> Response {
    let body = serde_json::json!({
        "code": code,
        "message": message,
        "current": current,
    });
    (status, Json(body)).into_response()
}

/// The project roots of the files service, keyed by project identifier.
#[derive(Default)]
pub struct FilesState {
    roots: RwLock<HashMap<String, Arc<WorkspaceRoot>>>,
}

impl FilesState {
    /// Registers every stored project. A project whose folder can no longer be opened is logged and left out.
    #[must_use]
    pub fn from_store(store: &Store) -> Self {
        let state = Self::default();
        match store.list_projects() {
            Ok(projects) => {
                for project in projects {
                    if let Err(err) = state.register(project.id.as_str(), Path::new(&project.path)) {
                        tracing::error!(target: "files", root = project.id.as_str(), error = ?err, "project root not registered");
                    }
                }
            }
            Err(err) => {
                tracing::error!(target: "files", error = %err, "could not list projects for the files service");
            }
        }
        state
    }

    /// Registers the folder `path` as the root of project `id`, replacing an earlier registration.
    ///
    /// # Errors
    ///
    /// The errors of [`WorkspaceRoot::register`]: the folder must exist and be a directory.
    pub fn register(&self, id: &str, path: &Path) -> Result<(), FilesError> {
        let root = WorkspaceRoot::register(path)?;
        self.write().insert(id.to_owned(), Arc::new(root));
        Ok(())
    }

    /// Drops the root of project `id`. An unknown identifier is ignored.
    pub fn forget(&self, id: &str) {
        self.write().remove(id);
    }

    /// The root registered for project `id`, if any.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Arc<WorkspaceRoot>> {
        self.read().get(id).cloned()
    }

    fn read(&self) -> RwLockReadGuard<'_, HashMap<String, Arc<WorkspaceRoot>>> {
        self.roots.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, HashMap<String, Arc<WorkspaceRoot>>> {
        self.roots.write().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Registers a project's folder when the project is added. A folder that cannot be opened is logged, not fatal.
pub(crate) fn register_project(state: &AppState, id: &ProjectId, path: &str) {
    if let Err(err) = state.files.register(id.as_str(), Path::new(path)) {
        tracing::error!(target: "files", root = id.as_str(), error = ?err, "project root not registered");
    }
}

/// Drops a project's root when the project is removed.
pub(crate) fn forget_project(state: &AppState, id: &ProjectId) {
    state.files.forget(id.as_str());
}

/// Maps a files error to the HTTP error of its category. The message never contains a path.
#[must_use]
pub fn http_error(err: &FilesError) -> HttpError {
    match err {
        FilesError::PathEscapesRoot => HttpError::new(ErrorCode::BadRequest, "path escapes the project root"),
        FilesError::NotFound => HttpError::new(ErrorCode::NotFound, "file not found"),
        FilesError::NotADirectory => HttpError::new(ErrorCode::BadRequest, "path is not a directory"),
        FilesError::NotAFile => HttpError::new(ErrorCode::BadRequest, "path is not a file"),
        FilesError::Io(kind) => HttpError::new(ErrorCode::Internal, format!("I/O error: {kind:?}")),
        FilesError::InvalidPath(_) => HttpError::new(ErrorCode::BadRequest, "invalid path"),
        FilesError::Conflict { .. } => HttpError::new(ErrorCode::Conflict, "file changed on disk"),
        FilesError::TooLarge { .. } => HttpError::new(ErrorCode::BadRequest, "file is too large to open"),
        FilesError::NotText => HttpError::new(ErrorCode::BadRequest, "file is not text"),
    }
}

/// Logs a refused or failed file request (route, root identifier and relative path only, never contents) and maps
/// the error with [`http_error`].
pub fn refuse(route: &'static str, root: &str, path: &str, err: &FilesError) -> HttpError {
    tracing::info!(target: "files", route, root, path, error = ?err, "file request refused");
    http_error(err)
}
