//! The repository-trust gate of the git panel (audit 06 F02), as pure rules.
//!
//! The server refuses a git write with 409 ("… can run programs (…). Confirm to continue") until the user
//! confirms the repository (`GIT_TRUST`). The panel turns exactly that refusal into a "Trust repository"
//! button, remembers the refused operation (route + JSON body) in [`crate::git::state::GitState`], and
//! replays it after the trust call succeeds. Every other 409 (stale diff, dirty tree, unmerged branch,
//! "confirmation required") keeps its existing handling and must never be mistaken for a trust refusal.

use dirigent_protocol::api::GitRepoRequest;
use dirigent_types::RepoStatus;

/// One refused git operation, remembered so it can be sent again after trusting the repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingGitOp {
    /// The route constant the operation was sent to.
    pub path: &'static str,
    /// The JSON body it was sent with.
    pub body: serde_json::Value,
}

/// True when the server refused `operation` with HTTP `status` and `message` because the repository's
/// config can run programs and is not trusted yet. The server names the risky keys and ends with
/// "Confirm to continue" (see `require_trusted` in the server's git guard).
#[must_use]
pub fn is_trust_error(status: u16, message: &str) -> bool {
    status == 409 && (message.contains("Confirm to continue") || message.contains("can run programs"))
}

/// Body of `git/trust`.
#[must_use]
pub fn trust_request(repo: dirigent_protocol::api::RepoRef) -> GitRepoRequest {
    GitRepoRequest { repo }
}

/// The repository status inside a git operation's answer, when the answer carries one. The status
/// responses wrap it as `{status}`, the operation responses carry it directly under the same key.
#[must_use]
pub fn status_from_response(value: &serde_json::Value) -> Option<RepoStatus> {
    serde_json::from_value(value.get("status")?.clone()).ok()
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::RepoRef;
    use dirigent_types::ProjectId;
    use serde_json::json;

    use super::{is_trust_error, status_from_response, trust_request};

    const TRUST: &str = "This repository's config can run programs (core.fsmonitor). Confirm to continue";

    #[test]
    fn only_the_trust_refusal_is_a_trust_error() {
        assert!(is_trust_error(409, TRUST));
        // Other 409s keep their own handling (stale diff, dirty checkout, unmerged branch, confirmation).
        assert!(!is_trust_error(409, "the diff changed since it was shown"));
        assert!(!is_trust_error(409, "confirmation required"));
        assert!(!is_trust_error(409, "Your local changes would be overwritten"));
        // The same words under another status are not the trust gate.
        assert!(!is_trust_error(400, TRUST));
        assert!(!is_trust_error(0, TRUST));
        assert!(!is_trust_error(409, ""));
    }

    #[test]
    fn trust_request_names_the_repository() {
        let repo = RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None };
        let expected = json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}});
        assert_eq!(serde_json::to_value(trust_request(repo)).ok(), Some(expected));
    }

    #[test]
    fn status_is_read_from_status_and_operation_answers() {
        let status = json!({
            "root": "/r", "head": {"branch": "main", "oid": null, "detached": false,
            "unborn": false, "upstream": null, "ahead": null, "behind": null},
            "entries": [], "operation": null, "truncated": false, "revision": 7
        });
        let wrapped = json!({"status": status});
        assert_eq!(status_from_response(&wrapped).map(|s| s.revision), Some(7));
        // Answers without a status (branch delete, stash drop) simply have none to store.
        assert_eq!(status_from_response(&json!({"performed": true})), None);
        assert_eq!(status_from_response(&json!(null)), None);
        assert_eq!(status_from_response(&json!({"status": "nope"})), None);
    }
}
