//! Branches and stashes: list, create, checkout, delete and the stash routes. Writes hold the root lock, pass the
//! trust gate and publish a change event. Deletes, drops and clears preview until `confirm` is set. Every performed
//! change is audited with counts only, never file names.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::post;
use dirigent_git::GitError;
use dirigent_git::branch::CheckoutOutcome;
use dirigent_git::repo::Repo;
use dirigent_protocol::api::{
    ErrorCode, GitBranchCreateRequest, GitBranchDeleteRequest, GitBranchDeleteResponse, GitCheckoutRequest,
    GitCheckoutResponse, GitConfirmRequest, GitOperationResponse, GitRepoRequest, GitStashDropRequest,
    GitStashDropResponse, GitStashPushRequest, GitStashRefRequest, GitStatusResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::{BranchList, StashList};

use super::error::audit;
use super::fresh_status;
use super::guard::require_trusted;
use super::resolve::{Resolved, resolve};
use crate::app::AppState;
use crate::error::HttpError;

/// Resolves the repository, takes its write lock and passes the trust gate. Every write route starts here.
async fn begin(
    state: &AppState,
    reference: &RepoRef,
) -> Result<(Resolved, tokio::sync::OwnedMutexGuard<()>), HttpError> {
    let resolved = resolve(state, reference).await?;
    let guard = state.git.lock(&resolved.root).await;
    require_trusted(state, &resolved.repo).await?;
    Ok((resolved, guard))
}

/// `POST /api/v1/git/branches`: local and remote-tracking branches, with the current one and upstreams.
async fn branches(
    State(state): State<AppState>,
    Json(req): Json<GitRepoRequest>,
) -> Result<Json<BranchList>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    Ok(Json(resolved.repo.branches().await?))
}

/// `POST /api/v1/git/branch/create`: creates a branch, optionally switching to it.
async fn branch_create(
    State(state): State<AppState>,
    Json(req): Json<GitBranchCreateRequest>,
) -> Result<Json<GitStatusResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let repo = &resolved.repo;
    let result = repo.create_branch(&req.name, req.start.as_deref(), req.checkout).await;
    state.git.touch(&resolved.root);
    result?;
    audit("git.branch.create", &resolved.root, &format!("checkout={}", req.checkout));
    Ok(Json(GitStatusResponse { status: fresh_status(&state, repo).await? }))
}

/// `POST /api/v1/git/checkout`: switches to `target`. A branch checked out in another worktree is reported with
/// that worktree's path and nothing is switched.
async fn checkout(
    State(state): State<AppState>,
    Json(req): Json<GitCheckoutRequest>,
) -> Result<Json<GitCheckoutResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let repo = &resolved.repo;
    let result = switch(repo, &req.target, req.stash_first).await;
    state.git.touch(&resolved.root);
    let worktree_path = result?;
    let detail = format!("stash_first={} switched={}", req.stash_first, worktree_path.is_none());
    audit("git.checkout", &resolved.root, &detail);
    Ok(Json(GitCheckoutResponse { status: fresh_status(&state, repo).await?, worktree_path }))
}

/// Switches to `target`; returns the other worktree's path when the branch is checked out there (no switch).
async fn switch(repo: &Repo, target: &str, stash_first: bool) -> Result<Option<String>, HttpError> {
    let held = repo
        .branches()
        .await?
        .local
        .into_iter()
        .find(|b| b.name == target && !b.current)
        .and_then(|b| b.worktree);
    if let Some(path) = held {
        return Ok(Some(path));
    }
    if stash_first {
        return switch_with_stash(repo, target).await;
    }
    match repo.checkout(target).await? {
        CheckoutOutcome::Switched => Ok(None),
        CheckoutOutcome::OtherWorktree(path) => Ok(Some(path)),
    }
}

/// Stashes local changes, switches, and pops the stash back when the switch does not happen. The stash stays when the
/// switch succeeds. A failed pop-back is named in the error message so the user knows where the work went.
async fn switch_with_stash(repo: &Repo, target: &str) -> Result<Option<String>, HttpError> {
    let message = format!("dirigent: before switch to {target}");
    let pushed = match repo.stash_push(Some(&message), true, false).await {
        Ok(_) => true,
        // Nothing to save: the switch needs no stash.
        Err(GitError::Conflict(_)) => false,
        Err(err) => return Err(err.into()),
    };
    let outcome = repo.checkout(target).await;
    if let Ok(CheckoutOutcome::Switched) = outcome {
        return Ok(None);
    }
    if pushed && let Some(reason) = pop_back(repo).await {
        return Err(HttpError::new(
            ErrorCode::Conflict,
            format!("the switch did not happen and the stash could not be popped back: {reason}"),
        ));
    }
    match outcome {
        Ok(CheckoutOutcome::OtherWorktree(path)) => Ok(Some(path)),
        Ok(CheckoutOutcome::Switched) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Pops the newest stash entry, the one `switch_with_stash` just saved. Returns the reason when the pop did not
/// complete; `None` on success.
async fn pop_back(repo: &Repo) -> Option<String> {
    match repo.stash_pop(0).await {
        Ok(result) if result.completed => None,
        Ok(result) if result.message.is_empty() => Some("conflicts".to_owned()),
        Ok(result) => Some(result.message),
        Err(_) => Some("git command failed".to_owned()),
    }
}

/// `POST /api/v1/git/branch/delete`: without `confirm` previews the commits only this branch holds; with it deletes.
async fn branch_delete(
    State(state): State<AppState>,
    Json(req): Json<GitBranchDeleteRequest>,
) -> Result<Json<GitBranchDeleteResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let repo = &resolved.repo;
    if !req.confirm {
        let unmerged_commits = repo.delete_branch_preview(&req.name).await?;
        return Ok(Json(GitBranchDeleteResponse { performed: false, unmerged_commits }));
    }
    let result = repo.delete_branch(&req.name, req.force).await;
    state.git.touch(&resolved.root);
    result?;
    audit("git.branch.delete", &resolved.root, &format!("force={}", req.force));
    Ok(Json(GitBranchDeleteResponse { performed: true, unmerged_commits: Vec::new() }))
}

/// `POST /api/v1/git/stash/list`: the stash, newest first.
async fn stash_list(
    State(state): State<AppState>,
    Json(req): Json<GitRepoRequest>,
) -> Result<Json<StashList>, HttpError> {
    let resolved = resolve(&state, &req.repo).await?;
    Ok(Json(resolved.repo.stash_list().await?))
}

/// `POST /api/v1/git/stash/push`: saves local changes, untracked files included when asked.
async fn stash_push(
    State(state): State<AppState>,
    Json(req): Json<GitStashPushRequest>,
) -> Result<Json<StashList>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let result =
        resolved.repo.stash_push(req.message.as_deref(), req.include_untracked, req.keep_index).await;
    state.git.touch(&resolved.root);
    let list = result?;
    audit("git.stash.push", &resolved.root, &format!("entries={}", list.entries.len()));
    Ok(Json(list))
}

/// Shared answer of apply and pop: completion, the conflicted files with their kinds, git's message and the status.
async fn operation_answer(
    state: &AppState,
    resolved: &Resolved,
    result: dirigent_git::OperationResult,
) -> Result<GitOperationResponse, HttpError> {
    let conflicts = if result.completed {
        Vec::new()
    } else {
        let list = resolved.repo.conflicts().await?;
        list.files.into_iter().filter(|f| result.conflicts.contains(&f.path)).collect()
    };
    state.git.touch(&resolved.root);
    let status = fresh_status(state, &resolved.repo).await?;
    Ok(GitOperationResponse { completed: result.completed, conflicts, message: result.message, status })
}

/// `POST /api/v1/git/stash/apply`: applies a stash entry and keeps it.
async fn stash_apply(
    State(state): State<AppState>,
    Json(req): Json<GitStashRefRequest>,
) -> Result<Json<GitOperationResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let result = resolved.repo.stash_apply(req.index).await?;
    audit("git.stash.apply", &resolved.root, &format!("completed={}", result.completed));
    Ok(Json(operation_answer(&state, &resolved, result).await?))
}

/// `POST /api/v1/git/stash/pop`: applies a stash entry and drops it; a conflict keeps the entry.
async fn stash_pop(
    State(state): State<AppState>,
    Json(req): Json<GitStashRefRequest>,
) -> Result<Json<GitOperationResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let result = resolved.repo.stash_pop(req.index).await?;
    audit("git.stash.pop", &resolved.root, &format!("completed={}", result.completed));
    Ok(Json(operation_answer(&state, &resolved, result).await?))
}

/// `POST /api/v1/git/stash/drop`: without `confirm` lists the entries that would go; with it drops the one entry.
async fn stash_drop(
    State(state): State<AppState>,
    Json(req): Json<GitStashDropRequest>,
) -> Result<Json<GitStashDropResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let repo = &resolved.repo;
    if !req.confirm {
        let entries = repo.stash_list().await?.entries.into_iter().filter(|e| e.index == req.index).collect();
        return Ok(Json(GitStashDropResponse { performed: false, entries }));
    }
    let result = repo.stash_drop(req.index).await;
    state.git.touch(&resolved.root);
    result?;
    audit("git.stash.drop", &resolved.root, "entries=1");
    Ok(Json(GitStashDropResponse { performed: true, entries: Vec::new() }))
}

/// `POST /api/v1/git/stash/clear`: without `confirm` lists every entry; with it removes them all.
async fn stash_clear(
    State(state): State<AppState>,
    Json(req): Json<GitConfirmRequest>,
) -> Result<Json<GitStashDropResponse>, HttpError> {
    let (resolved, _guard) = begin(&state, &req.repo).await?;
    let repo = &resolved.repo;
    if !req.confirm {
        let entries = repo.stash_list().await?.entries;
        return Ok(Json(GitStashDropResponse { performed: false, entries }));
    }
    let count = repo.stash_list().await?.entries.len();
    let result = repo.stash_clear().await;
    state.git.touch(&resolved.root);
    result?;
    audit("git.stash.clear", &resolved.root, &format!("entries={count}"));
    Ok(Json(GitStashDropResponse { performed: true, entries: Vec::new() }))
}

/// Registers the branch and stash routes; `git/mod.rs` merges this router.
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::GIT_BRANCHES, post(branches))
        .route(routes::GIT_BRANCH_CREATE, post(branch_create))
        .route(routes::GIT_CHECKOUT, post(checkout))
        .route(routes::GIT_BRANCH_DELETE, post(branch_delete))
        .route(routes::GIT_STASH_LIST, post(stash_list))
        .route(routes::GIT_STASH_PUSH, post(stash_push))
        .route(routes::GIT_STASH_APPLY, post(stash_apply))
        .route(routes::GIT_STASH_POP, post(stash_pop))
        .route(routes::GIT_STASH_DROP, post(stash_drop))
        .route(routes::GIT_STASH_CLEAR, post(stash_clear))
}
