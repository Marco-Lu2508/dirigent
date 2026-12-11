//! Trust gate of the git routes: a repository whose configuration can run programs needs confirmation before a write
//! that could run them, and the confirmation lasts for this server run only.
//!
//! The gate revalidates on every write: it re-reads the effective configuration (includes counted) and compares
//! its fingerprint with the one confirmed earlier. A configuration changed after the confirmation — a new filter,
//! an edited signing program, a hook path — is refused again, naming the keys now present. The residual window
//! between this revalidation (a read-only `git config` call) and the write itself cannot be closed without
//! holding the repository still; a writer sharing the workspace could swap the configuration in between.

use axum::Json;
use axum::extract::State;
use dirigent_git::repo::{Repo, RiskyConfigEntry, risky_fingerprint};
use dirigent_protocol::api::{Ack, ErrorCode, GitRepoRequest};

use crate::app::AppState;
use crate::error::HttpError;

/// Most configuration keys named in the refusal; the rest are counted.
const MAX_NAMED: usize = 5;

/// The refusal text naming up to [`MAX_NAMED`] risky keys found in the repository.
fn refusal(entries: &[RiskyConfigEntry]) -> HttpError {
    let mut keys: Vec<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    let named: Vec<&str> = keys.iter().take(MAX_NAMED).copied().collect();
    let mut list = named.join(", ");
    if keys.len() > MAX_NAMED {
        use std::fmt::Write as _;
        let _ = write!(list, " and {} more", keys.len() - MAX_NAMED);
    }
    HttpError::new(
        ErrorCode::Conflict,
        format!("This repository's config can run programs ({list}). Confirm to continue"),
    )
}

/// Passes when the repository's effective configuration names no program, or when the fingerprint confirmed
/// earlier this run still matches the configuration as it stands now.
///
/// # Errors
/// 409 naming up to five risky keys when the configuration can run programs and is not (or no longer) trusted.
pub async fn require_trusted(state: &AppState, repo: &Repo) -> Result<(), HttpError> {
    let entries = repo.risky_config_entries().await?;
    if entries.is_empty() {
        return Ok(());
    }
    if state.git.trusted_fingerprint(repo.root()).as_deref() == Some(risky_fingerprint(&entries).as_str()) {
        return Ok(());
    }
    Err(refusal(&entries))
}

/// `POST /api/v1/git/trust`: confirms the repository's configuration as it stands now, for this server run,
/// and audits it. The confirmation is bound to the configuration's fingerprint (see the module docs).
pub(crate) async fn trust(
    State(state): State<AppState>,
    Json(req): Json<GitRepoRequest>,
) -> Result<Json<Ack>, HttpError> {
    let resolved = super::resolve::resolve(&state, &req.repo).await?;
    let root = resolved.root.clone();
    let fingerprint = resolved.repo.trust_fingerprint().await?;
    state.git.trust(root.clone(), fingerprint);
    super::error::audit("git.trust", &root, "trusted");
    Ok(Json(Ack { ok: true }))
}
