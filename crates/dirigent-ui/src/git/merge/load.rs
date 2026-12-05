//! Calls of the merge editor: the conflict model, the whole-side resolution and the resolve call. The async wrappers
//! read the CSRF token from `Ctx` and report errors through the same banner as the other git calls.

use dirigent_protocol::api::{
    GitConflictRef, GitConflictResolveRequest, GitConflictSideRequest, GitStatusResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::RepoStatus;
use dirigent_types::merge::{ConflictModel, ConflictSide};

use leptos::prelude::*;

use crate::api::{CommandError, post};
use crate::app::Ctx;

/// Body of `git/conflict/model`.
#[must_use]
pub fn request_model(repo: RepoRef, path: &str) -> GitConflictRef {
    GitConflictRef { repo, path: path.to_owned() }
}

/// Body of `git/conflict/side`.
#[must_use]
pub fn request_side(repo: RepoRef, path: &str, side: ConflictSide) -> GitConflictSideRequest {
    GitConflictSideRequest { repo, path: path.to_owned(), side }
}

/// The repository the editor works on, or an error when none is selected.
fn repo_of(ctx: Ctx) -> Result<RepoRef, CommandError> {
    ctx.state
        .with_untracked(|s| s.git.repo.clone())
        .ok_or_else(|| CommandError { status: 0, message: "No repository is selected.".to_owned() })
}

/// Reads the merge model of `path`.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn conflict_model(ctx: Ctx, path: &str) -> Result<ConflictModel, CommandError> {
    let repo = repo_of(ctx)?;
    let body = request_model(repo, path);
    let csrf = ctx.csrf.get_untracked();
    let result = post::<GitConflictRef, ConflictModel>(routes::GIT_CONFLICT_MODEL, Some(&csrf), &body).await;
    if let Err(err) = &result {
        ctx.error.set(Some(err.message.clone()));
    }
    result
}

/// Takes one whole side of `path`, or deletes it.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn conflict_side(ctx: Ctx, path: &str, side: ConflictSide) -> Result<RepoStatus, CommandError> {
    let repo = repo_of(ctx)?;
    let body = request_side(repo, path, side);
    let csrf = ctx.csrf.get_untracked();
    let result =
        post::<GitConflictSideRequest, GitStatusResponse>(routes::GIT_CONFLICT_SIDE, Some(&csrf), &body)
            .await;
    match result {
        Ok(found) => Ok(found.status),
        Err(err) => {
            ctx.error.set(Some(err.message.clone()));
            Err(err)
        }
    }
}

/// Writes the resolved text of `path`. `token` is the one of the model the user resolved against.
///
/// # Errors
///
/// Returns the server's error; a 409 means the file changed on disk.
pub async fn resolve(ctx: Ctx, path: &str, token: &str, text: &str) -> Result<RepoStatus, CommandError> {
    let repo = repo_of(ctx)?;
    let body: GitConflictResolveRequest = super::panes::vm::request_resolve(repo, path, token, text);
    let csrf = ctx.csrf.get_untracked();
    let result = post::<GitConflictResolveRequest, GitStatusResponse>(
        routes::GIT_CONFLICT_RESOLVE,
        Some(&csrf),
        &body,
    )
    .await;
    match result {
        Ok(found) => Ok(found.status),
        Err(err) => {
            if err.status != 409 {
                ctx.error.set(Some(err.message.clone()));
            }
            Err(err)
        }
    }
}
