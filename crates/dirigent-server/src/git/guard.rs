//! Trust gate of the git routes: a repository whose configuration can run programs needs confirmation before a write
//! that could run them, and the confirmation lasts for this server run only.

use axum::Json;
use axum::extract::State;
use dirigent_git::repo::Repo;
use dirigent_protocol::api::{Ack, ErrorCode, GitRepoRequest};

use crate::app::AppState;
use crate::error::HttpError;

/// Most configuration keys named in the refusal; the rest are counted.
const MAX_NAMED: usize = 5;

/// Passes when the repository's root is trusted for this run or its configuration names no program.
///
/// # Errors
/// 409 naming up to five risky keys when the configuration can run programs and the root is not trusted.
pub async fn require_trusted(state: &AppState, repo: &Repo) -> Result<(), HttpError> {
    if state.git.is_trusted(repo.root()) {
        return Ok(());
    }
    let keys = repo.risky_config().await?;
    if keys.is_empty() {
        return Ok(());
    }
    let named: Vec<&str> = keys.iter().take(MAX_NAMED).map(String::as_str).collect();
    let mut list = named.join(", ");
    if keys.len() > MAX_NAMED {
        use std::fmt::Write as _;
        let _ = write!(list, " and {} more", keys.len() - MAX_NAMED);
    }
    Err(HttpError::new(
        ErrorCode::Conflict,
        format!("This repository's config can run programs ({list}). Confirm to continue"),
    ))
}

/// `POST /api/v1/git/trust`: confirms the repository's configuration for this server run and audits it.
pub(crate) async fn trust(
    State(state): State<AppState>,
    Json(req): Json<GitRepoRequest>,
) -> Result<Json<Ack>, HttpError> {
    let resolved = super::resolve::resolve(&state, &req.repo).await?;
    let root = resolved.root.clone();
    state.git.trust(root.clone());
    super::error::audit("git.trust", &root, "trusted");
    Ok(Json(Ack { ok: true }))
}
