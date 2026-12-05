//! Operations: merge, rebase, abort, continue and conflict resolution (GIT23). Writes take the root lock and pass the
//! trust gate; the reads of the conflict list and the conflict model take no lock.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_git::operation::{MergeSpec, OperationResult};
use dirigent_git::repo::Repo;
use dirigent_git::watch::GitChange;
use dirigent_protocol::api::{
    GitConflictRef, GitConflictResolveRequest, GitConflictSideRequest, GitMergeRequest, GitOperationRef,
    GitOperationResponse, GitRebaseRequest, GitRepoRequest, GitStatusResponse,
};
use dirigent_protocol::routes;
use dirigent_types::{ConflictList, ConflictModel};

use super::fresh_status;
use super::guard::require_trusted;
use super::resolve::resolve;
use crate::app::AppState;
use crate::error::HttpError;

/// Flags of an operation that moves HEAD or changes the operation state.
const OPERATION: GitChange = GitChange { head: true, index: true, refs: true, operation: true };
/// Flags of a conflict resolution: the index changes and the set of unmerged paths with it.
const INDEX: GitChange = GitChange { head: false, index: true, refs: false, operation: true };

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::GIT_MERGE, post(merge))
        .route(routes::GIT_REBASE, post(rebase))
        .route(routes::GIT_ABORT, post(abort))
        .route(routes::GIT_CONTINUE, post(continue_op))
        .route(routes::GIT_CONFLICTS, post(conflicts))
        .route(routes::GIT_CONFLICT_MODEL, post(conflict_model))
        .route(routes::GIT_CONFLICT_RESOLVE, post(conflict_resolve))
        .route(routes::GIT_CONFLICT_SIDE, post(conflict_side))
}

/// Builds the response of a merge, rebase or continue: the still conflicted files with their kinds, and the status.
async fn operation_response(
    state: &AppState,
    repo: &Repo,
    result: OperationResult,
) -> Result<GitOperationResponse, HttpError> {
    let conflicts = if result.completed { Vec::new() } else { repo.conflicts().await?.files };
    let status = fresh_status(state, repo).await?;
    Ok(GitOperationResponse { completed: result.completed, conflicts, message: result.message, status })
}

/// `POST /api/v1/git/merge`: merges `rev` into the current branch. Audits the number of conflicted paths only.
async fn merge(
    State(state): State<AppState>,
    Json(req): Json<GitMergeRequest>,
) -> Result<Json<GitOperationResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    let spec = MergeSpec { rev: req.rev, no_ff: req.no_ff, squash: req.squash };
    let author = state.settings.get().git.author.clone();
    let result = resolved.repo.merge(&spec, author.as_ref()).await?;
    super::error::audit("merge", &resolved.root, &format!("conflicts={}", result.conflicts.len()));
    state.git.notify(&resolved.root, OPERATION);
    Ok(Json(operation_response(&state, &resolved.repo, result).await?))
}

/// `POST /api/v1/git/rebase`: rebases the current branch onto `onto`.
async fn rebase(
    State(state): State<AppState>,
    Json(req): Json<GitRebaseRequest>,
) -> Result<Json<GitOperationResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    let author = state.settings.get().git.author.clone();
    let result = resolved.repo.rebase(&req.onto, author.as_ref()).await?;
    super::error::audit("rebase", &resolved.root, &format!("conflicts={}", result.conflicts.len()));
    state.git.notify(&resolved.root, OPERATION);
    Ok(Json(operation_response(&state, &resolved.repo, result).await?))
}

/// `POST /api/v1/git/abort`: aborts the merge or rebase in progress and returns the fresh status.
async fn abort(
    State(state): State<AppState>,
    Json(req): Json<GitOperationRef>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    resolved.repo.abort(req.operation).await?;
    super::error::audit("abort", &resolved.root, "operation");
    state.git.notify(&resolved.root, OPERATION);
    Ok(Json(GitStatusResponse { status: fresh_status(&state, &resolved.repo).await? }))
}

/// `POST /api/v1/git/continue`: finishes the merge or rebase once no path is unmerged.
async fn continue_op(
    State(state): State<AppState>,
    Json(req): Json<GitOperationRef>,
) -> Result<Json<GitOperationResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    let author = state.settings.get().git.author.clone();
    let result = resolved.repo.continue_op(req.operation, author.as_ref()).await?;
    super::error::audit("continue", &resolved.root, &format!("conflicts={}", result.conflicts.len()));
    state.git.notify(&resolved.root, OPERATION);
    Ok(Json(operation_response(&state, &resolved.repo, result).await?))
}

/// `POST /api/v1/git/conflicts`: the conflicted paths with their kinds and the operation in progress. No lock.
async fn conflicts(
    State(state): State<AppState>,
    Json(req): Json<GitRepoRequest>,
) -> Result<Json<ConflictList>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    Ok(Json(resolved.repo.conflicts().await?))
}

/// `POST /api/v1/git/conflict/model`: the three-way model of one conflicted file. Takes no lock: the merge editor
/// reads it while the user edits.
async fn conflict_model(
    State(state): State<AppState>,
    Json(req): Json<GitConflictRef>,
) -> Result<Json<ConflictModel>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    Ok(Json(resolved.repo.conflict_model(&req.path).await?))
}

/// `POST /api/v1/git/conflict/resolve`: writes the resolved text of one file. A stale token is 409 and changes nothing.
async fn conflict_resolve(
    State(state): State<AppState>,
    Json(req): Json<GitConflictResolveRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    resolved.repo.resolve(&req.path, &req.text, &req.token).await?;
    super::error::audit("conflict.resolve", &resolved.root, "paths=1");
    state.git.notify(&resolved.root, INDEX);
    Ok(Json(GitStatusResponse { status: fresh_status(&state, &resolved.repo).await? }))
}

/// `POST /api/v1/git/conflict/side`: takes one whole side of a conflicted file, or deletes it.
async fn conflict_side(
    State(state): State<AppState>,
    Json(req): Json<GitConflictSideRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    let _guard = state.git.lock(&resolved.root).await;
    require_trusted(&state, &resolved.repo).await?;
    resolved.repo.resolve_side(&req.path, req.side).await?;
    super::error::audit("conflict.side", &resolved.root, "paths=1");
    state.git.notify(&resolved.root, INDEX);
    Ok(Json(GitStatusResponse { status: fresh_status(&state, &resolved.repo).await? }))
}
