//! Reads of the repository: status, diffs, blobs, log and commit files. Read-only: no write lock and no trust gate.
//! Reads run with hardened git flags and cannot run filters (see `dirigent-git`).

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_git::commit::LogQuery;
use dirigent_git::diff::DiffQuery;
use dirigent_git::paths::{check_rel_path, check_rev};
use dirigent_git::status::UntrackedMode;
use dirigent_protocol::api::{
    ErrorCode, GitBlobRequest, GitDiffFileRequest, GitDiffFilesRequest, GitLogRequest, GitRevRequest,
    GitStatusRequest, GitStatusResponse,
};
use dirigent_protocol::routes;
use dirigent_types::{BlobContent, BlobRev, DiffFiles, DiffScope, FileDiff, LogPage};

use super::resolve::resolve;
use crate::app::AppState;
use crate::error::HttpError;

/// Most commits one log page returns.
const MAX_LIMIT: u32 = 200;
/// Largest log offset.
const MAX_OFFSET: u32 = 1_000_000;
/// Largest context of a single-file diff, in lines.
const MAX_CONTEXT: u32 = 100;
/// Longest author filter in bytes.
const MAX_TEXT: usize = 4096;
/// Largest blob whose content is read; a bigger one is reported by size only.
const MAX_BLOB_BYTES: usize = 8 * 1024 * 1024;

/// Checks one revision with the shared rule of `dirigent-git`.
fn rev_ok(rev: &str) -> Result<(), HttpError> {
    check_rev(rev).map(|_| ()).map_err(HttpError::from)
}

/// Checks the revisions a scope names.
fn check_scope(scope: &DiffScope) -> Result<(), HttpError> {
    match scope {
        DiffScope::Commit { rev } => rev_ok(rev),
        DiffScope::Range { from, to } => {
            rev_ok(from)?;
            rev_ok(to)
        }
        DiffScope::WorkTree | DiffScope::Staged | DiffScope::Head | DiffScope::Stash { .. } => Ok(()),
    }
}

/// Options of a diff: the request's value when given, otherwise the settings. Context is limited to 0 to 100.
fn diff_options(
    state: &AppState,
    ignore: Option<bool>,
    context: Option<u32>,
) -> Result<DiffQuery, HttpError> {
    let settings = state.settings.get();
    let context = context.unwrap_or(settings.git.context_lines);
    if context > MAX_CONTEXT {
        return Err(HttpError::new(ErrorCode::BadRequest, "context must be 0 to 100 lines"));
    }
    Ok(DiffQuery { context, ignore_whitespace: ignore.unwrap_or(settings.git.ignore_whitespace) })
}

/// `POST /api/v1/git/status`: the status of the repository, with the operation in progress and the revision.
/// Starts the watcher of the root so later changes publish events.
async fn status(
    State(state): State<AppState>,
    Json(req): Json<GitStatusRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    state.git.ensure_watcher(&resolved.root).await?;
    let status = if req.all_untracked {
        let mut status = resolved.repo.status(UntrackedMode::All).await?;
        status.operation = resolved.repo.operation_state().await?;
        status.revision = state.git.revision(&resolved.root);
        status
    } else {
        super::fresh_status(&state, &resolved.repo).await?
    };
    Ok(Json(GitStatusResponse { status }))
}

/// `POST /api/v1/git/diff/files`: the changed files of a scope, with per-file counts.
async fn diff_files(
    State(state): State<AppState>,
    Json(req): Json<GitDiffFilesRequest>,
) -> Result<Json<DiffFiles>, HttpError> {
    check_scope(&req.scope)?;
    let options = diff_options(&state, req.ignore_whitespace, None)?;
    let resolved = resolve(&state, &req.repo).await?;
    let files = resolved.repo.diff_files(&req.scope, &options).await?;
    Ok(Json(files))
}

/// `POST /api/v1/git/diff/file`: the full diff of one file in a scope.
async fn diff_file(
    State(state): State<AppState>,
    Json(req): Json<GitDiffFileRequest>,
) -> Result<Json<FileDiff>, HttpError> {
    check_scope(&req.scope)?;
    check_rel_path(&req.path).map_err(HttpError::from)?;
    let options = diff_options(&state, req.ignore_whitespace, req.context)?;
    let resolved = resolve(&state, &req.repo).await?;
    let file = resolved.repo.diff_file(&req.scope, &req.path, &options).await?;
    Ok(Json(file))
}

/// `POST /api/v1/git/blob`: the content of one file at one revision, as text, an image or binary.
async fn blob(
    State(state): State<AppState>,
    Json(req): Json<GitBlobRequest>,
) -> Result<Json<BlobContent>, HttpError> {
    check_rel_path(&req.path).map_err(HttpError::from)?;
    if let BlobRev::Rev { rev } = &req.rev {
        rev_ok(rev)?;
    }
    let resolved = resolve(&state, &req.repo).await?;
    let content = resolved.repo.blob(&req.rev, &req.path, MAX_BLOB_BYTES).await?;
    Ok(Json(content))
}

/// `POST /api/v1/git/log`: one page of the commit log, newest first.
async fn log(
    State(state): State<AppState>,
    Json(req): Json<GitLogRequest>,
) -> Result<Json<LogPage>, HttpError> {
    if !(1..=MAX_LIMIT).contains(&req.limit) {
        return Err(HttpError::new(ErrorCode::BadRequest, "limit must be 1 to 200"));
    }
    if req.offset > MAX_OFFSET {
        return Err(HttpError::new(ErrorCode::BadRequest, "offset is too large"));
    }
    if let Some(rev) = &req.rev {
        rev_ok(rev)?;
    }
    if let Some(path) = &req.path {
        check_rel_path(path).map_err(HttpError::from)?;
    }
    if req.author.as_ref().is_some_and(|author| author.len() > MAX_TEXT) {
        return Err(HttpError::new(ErrorCode::BadRequest, "author is too long"));
    }
    let resolved = resolve(&state, &req.repo).await?;
    let query =
        LogQuery { rev: req.rev, path: req.path, author: req.author, offset: req.offset, limit: req.limit };
    let page = resolved.repo.log(&query).await?;
    Ok(Json(page))
}

/// `POST /api/v1/git/commit-files`: the files one commit changed against its first parent.
async fn commit_files(
    State(state): State<AppState>,
    Json(req): Json<GitRevRequest>,
) -> Result<Json<DiffFiles>, HttpError> {
    rev_ok(&req.rev)?;
    let options = diff_options(&state, None, None)?;
    let resolved = resolve(&state, &req.repo).await?;
    let scope = DiffScope::Commit { rev: req.rev };
    let files = resolved.repo.diff_files(&scope, &options).await?;
    Ok(Json(files))
}

/// The read routes of the git service.
pub(super) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::GIT_STATUS, post(status))
        .route(routes::GIT_DIFF_FILES, post(diff_files))
        .route(routes::GIT_DIFF_FILE, post(diff_file))
        .route(routes::GIT_BLOB, post(blob))
        .route(routes::GIT_LOG, post(log))
        .route(routes::GIT_COMMIT_FILES, post(commit_files))
}
