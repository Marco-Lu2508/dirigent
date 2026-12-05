//! Maps `dirigent-git` errors to HTTP errors (part 2, section 3.2) and writes the audit entries of the git routes.

use std::path::Path;

use dirigent_git::GitError;
use dirigent_protocol::api::ErrorCode;

use crate::error::HttpError;

/// Message of a refused repository: the same sentence the resolver answers with.
pub(crate) const NOT_A_REPO: &str = "not a git repository";

impl From<GitError> for HttpError {
    fn from(err: GitError) -> Self {
        match err {
            GitError::NotInstalled => HttpError::new(ErrorCode::Unsupported, "git is not installed"),
            GitError::TooOld { found, needed } => HttpError::new(
                ErrorCode::Unsupported,
                format!("git {found} is too old, {needed} or newer is needed"),
            ),
            GitError::Unsupported(message) => HttpError::new(ErrorCode::Unsupported, message),
            GitError::Dubious => HttpError::new(ErrorCode::Forbidden, "repository owner is not trusted"),
            GitError::InvalidInput(message) => HttpError::new(ErrorCode::BadRequest, message),
            GitError::NotARepo => HttpError::new(ErrorCode::BadRequest, NOT_A_REPO),
            GitError::Conflict(message) => HttpError::new(ErrorCode::Conflict, message),
            GitError::Failed { stderr, .. } => {
                let first = stderr.lines().next().unwrap_or_default().trim();
                let message =
                    if first.is_empty() { "git command failed".to_owned() } else { first.to_owned() };
                HttpError::new(ErrorCode::BadRequest, message)
            }
            GitError::TooLarge => HttpError::new(ErrorCode::BadRequest, "the output is too large"),
            GitError::Timeout { command } => {
                tracing::error!(target: "git", %command, "git command timed out");
                HttpError::internal()
            }
            GitError::Io(err) => {
                tracing::error!(target: "git", error = %err, "git i/o failed");
                HttpError::internal()
            }
        }
    }
}

/// Writes one audit entry for a git operation. Only the repository's folder name and the caller's `detail` are
/// logged; file paths are never listed here, so callers pass counts in `detail` (for example `files=3`).
pub(crate) fn audit(op: &str, root: &Path, detail: &str) {
    let repo = root.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    tracing::info!(target: "audit", op, repo, detail, "git operation");
}
