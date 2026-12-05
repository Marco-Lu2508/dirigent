//! Writes of the repository: init, stage, unstage, hunks, discard, commit, reset, ignore. Every write takes the
//! root's write lock, checks trust (except `init`), runs the operation through `Repo`, publishes a change event and
//! answers with the fresh status.

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_git::commit::{CommitSpec, ResetMode as GitResetMode};
use dirigent_git::diff::DiffQuery;
use dirigent_git::paths::check_ref_name;
use dirigent_git::repo::Repo;
use dirigent_protocol::api::{
    ErrorCode, GitCommitRequest, GitCommitResponse, GitDiscardRequest, GitDiscardResponse, GitHunksRequest,
    GitInitRequest, GitPathsRequest, GitResetRequest, GitResetResponse, GitStatusResponse, ResetMode,
};
use dirigent_protocol::routes;
use dirigent_types::{DiffScope, FileDiff, RepoStatus};

use super::error::audit;
use super::fresh_status;
use super::guard::require_trusted;
use super::resolve::{Resolved, resolve, resolve_folder};
use crate::app::AppState;
use crate::error::HttpError;

/// Most paths one stage, unstage, discard or ignore call takes.
const MAX_PATHS: usize = 500;

/// Router of the write routes.
pub(super) fn router() -> axum::Router<AppState> {
    axum::Router::new()
        .route(routes::GIT_INIT, post(init))
        .route(routes::GIT_STAGE, post(stage))
        .route(routes::GIT_UNSTAGE, post(unstage))
        .route(routes::GIT_STAGE_HUNKS, post(stage_hunks))
        .route(routes::GIT_UNSTAGE_HUNKS, post(unstage_hunks))
        .route(routes::GIT_DISCARD, post(discard))
        .route(routes::GIT_DISCARD_HUNKS, post(discard_hunks))
        .route(routes::GIT_COMMIT, post(commit))
        .route(routes::GIT_RESET, post(reset))
        .route(routes::GIT_IGNORE_FILE, post(ignore))
}

/// Rejects a path list with fewer than `min` or more than [`MAX_PATHS`] entries.
fn check_count(paths: &[String], min: usize) -> Result<(), HttpError> {
    if paths.len() < min || paths.len() > MAX_PATHS {
        return Err(HttpError::new(
            ErrorCode::BadRequest,
            format!("between {min} and {MAX_PATHS} paths are needed"),
        ));
    }
    Ok(())
}

/// Publishes the change of `resolved` and returns its fresh status.
async fn finish(state: &AppState, resolved: &Resolved) -> Result<RepoStatus, HttpError> {
    state.git.touch(&resolved.root);
    fresh_status(state, &resolved.repo).await
}

/// `POST /api/v1/git/init`: creates a repository in a folder that is not one yet.
async fn init(
    State(state): State<AppState>,
    Json(req): Json<GitInitRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    if let Some(branch) = &req.initial_branch {
        check_ref_name(branch)?;
    }
    let folder = resolve_folder(&state, &req.repo).await?;
    let _guard = state.git.lock(&folder).await;
    if folder.join(".git").exists() {
        return Err(HttpError::new(ErrorCode::Conflict, "folder is already a repository"));
    }
    let repo = Repo::init(state.git.runner(), &folder, req.initial_branch.as_deref()).await?;
    audit("init", repo.root(), "created");
    state.git.touch(repo.root());
    let status = fresh_status(&state, &repo).await?;
    Ok(Json(GitStatusResponse { status }))
}

/// `POST /api/v1/git/stage`: stages the listed paths.
async fn stage(
    State(state): State<AppState>,
    Json(req): Json<GitPathsRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    check_count(&req.paths, 1)?;
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    resolved.repo.stage(&req.paths).await?;
    Ok(Json(GitStatusResponse { status: finish(&state, &resolved).await? }))
}

/// `POST /api/v1/git/unstage`: unstages the listed paths.
async fn unstage(
    State(state): State<AppState>,
    Json(req): Json<GitPathsRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    check_count(&req.paths, 1)?;
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    resolved.repo.unstage(&req.paths).await?;
    Ok(Json(GitStatusResponse { status: finish(&state, &resolved).await? }))
}

/// Which way a hunk request moves hunks.
#[derive(Clone, Copy)]
enum HunkAction {
    Stage,
    Unstage,
    Discard,
}

/// Runs a hunk request: the diff the user saw must still be current (token), then the hunks are applied.
async fn apply_hunks(
    state: &AppState,
    req: GitHunksRequest,
    action: HunkAction,
) -> Result<Json<GitStatusResponse>, HttpError> {
    let resolved = resolve(state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(state, &resolved.repo).await?;
    if matches!(action, HunkAction::Discard) && !req.confirm {
        return Err(HttpError::new(ErrorCode::Conflict, "confirmation required"));
    }
    let scope = match action {
        HunkAction::Unstage => DiffScope::Staged,
        HunkAction::Stage | HunkAction::Discard => DiffScope::WorkTree,
    };
    let opts = DiffQuery { context: state.settings.get().git.context_lines, ignore_whitespace: false };
    let file: FileDiff = resolved.repo.diff_file(&scope, &req.path, &opts).await?;
    if file.token != req.token {
        return Err(HttpError::new(ErrorCode::Conflict, "the diff changed since it was shown"));
    }
    match action {
        HunkAction::Stage => resolved.repo.stage_hunks(&file, &req.hunks, false).await?,
        HunkAction::Unstage => resolved.repo.stage_hunks(&file, &req.hunks, true).await?,
        HunkAction::Discard => resolved.repo.discard_hunks(&file, &req.hunks).await?,
    }
    Ok(Json(GitStatusResponse { status: finish(state, &resolved).await? }))
}

/// `POST /api/v1/git/stage-hunks`: stages the chosen hunks of one file.
async fn stage_hunks(
    State(state): State<AppState>,
    Json(req): Json<GitHunksRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    apply_hunks(&state, req, HunkAction::Stage).await
}

/// `POST /api/v1/git/unstage-hunks`: unstages the chosen hunks of one file.
async fn unstage_hunks(
    State(state): State<AppState>,
    Json(req): Json<GitHunksRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    apply_hunks(&state, req, HunkAction::Unstage).await
}

/// `POST /api/v1/git/discard-hunks`: reverts the chosen hunks in the work tree. Needs `confirm`.
async fn discard_hunks(
    State(state): State<AppState>,
    Json(req): Json<GitHunksRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    apply_hunks(&state, req, HunkAction::Discard).await
}

/// `POST /api/v1/git/discard`: previews without `confirm`; with it, reverts the paths and audits the counts.
async fn discard(
    State(state): State<AppState>,
    Json(req): Json<GitDiscardRequest>,
) -> Result<Json<GitDiscardResponse>, HttpError> {
    check_count(&req.paths, 1)?;
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    let preview = resolved.repo.discard_preview(&req.paths, req.include_untracked).await?;
    if !req.confirm {
        return Ok(Json(GitDiscardResponse {
            performed: false,
            files: preview.files,
            untracked: preview.untracked,
            status: None,
        }));
    }
    resolved.repo.discard(&req.paths, req.include_untracked).await?;
    let detail = format!("{} files, {} untracked", preview.files.len(), preview.untracked.len());
    audit("discard", &resolved.root, &detail);
    let status = finish(&state, &resolved).await?;
    Ok(Json(GitDiscardResponse {
        performed: true,
        files: preview.files,
        untracked: preview.untracked,
        status: Some(status),
    }))
}

/// `POST /api/v1/git/commit`: commits the staged changes (or `paths`), with the settings author as fallback identity.
async fn commit(
    State(state): State<AppState>,
    Json(req): Json<GitCommitRequest>,
) -> Result<Json<GitCommitResponse>, HttpError> {
    check_count(&req.paths, 0)?;
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    let spec = CommitSpec {
        message: req.message,
        paths: req.paths,
        amend: req.amend,
        allow_empty: req.allow_empty,
        signoff: req.signoff,
        author: state.settings.get().git.author.clone(),
    };
    let result = resolved.repo.commit(&spec).await?;
    audit("commit", &resolved.root, &format!("files={}", result.committed_files));
    let status = finish(&state, &resolved).await?;
    Ok(Json(GitCommitResponse { oid: result.oid, committed_files: result.committed_files, status }))
}

/// Maps the protocol reset mode to the `dirigent-git` one.
fn git_mode(mode: ResetMode) -> GitResetMode {
    match mode {
        ResetMode::Soft => GitResetMode::Soft,
        ResetMode::Mixed => GitResetMode::Mixed,
        ResetMode::Hard => GitResetMode::Hard,
    }
}

/// `POST /api/v1/git/reset`: a hard reset needs `confirm`; without it the response previews what would be lost.
async fn reset(
    State(state): State<AppState>,
    Json(req): Json<GitResetRequest>,
) -> Result<Json<GitResetResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    let preview = resolved.repo.reset_preview(&req.rev, git_mode(req.mode)).await?;
    if matches!(req.mode, ResetMode::Hard) && !req.confirm {
        return Ok(Json(GitResetResponse {
            performed: false,
            lost_files: preview.lost_files,
            lost_commits: preview.lost_commits,
            status: None,
        }));
    }
    resolved.repo.reset(&req.rev, git_mode(req.mode)).await?;
    let status = finish(&state, &resolved).await?;
    Ok(Json(GitResetResponse {
        performed: true,
        lost_files: preview.lost_files,
        lost_commits: preview.lost_commits,
        status: Some(status),
    }))
}

/// `POST /api/v1/git/ignore`: appends the listed paths to the repository's `.gitignore`.
async fn ignore(
    State(state): State<AppState>,
    Json(req): Json<GitPathsRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    check_count(&req.paths, 1)?;
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    resolved.repo.ignore_paths(&req.paths)?;
    Ok(Json(GitStatusResponse { status: finish(&state, &resolved).await? }))
}
