//! Pure rules of the commit box: when a commit is allowed, the subject-length hint and the request body.

use dirigent_protocol::api::{GitCommitRequest, RepoRef};

use crate::git::api::request_commit;

/// Longest subject line the hint accepts without a warning.
pub const SUBJECT_LIMIT: usize = 72;

/// Length of the subject line and whether it is over [`SUBJECT_LIMIT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubjectHint {
    /// Characters in the first line of the message.
    pub len: usize,
    /// True when `len` is over [`SUBJECT_LIMIT`].
    pub too_long: bool,
}

/// A commit needs a non-blank message and either staged files or an amend of the last commit.
#[must_use]
pub fn can_commit(message: &str, staged: usize, amend: bool) -> bool {
    !message.trim().is_empty() && (staged > 0 || amend)
}

/// Length hint of the subject (the first line) of `message`.
#[must_use]
pub fn subject_hint(message: &str) -> SubjectHint {
    let len = message.lines().next().unwrap_or("").chars().count();
    SubjectHint { len, too_long: len > SUBJECT_LIMIT }
}

/// Body of `git/commit` for the whole index: no paths, the message as typed.
#[must_use]
pub fn build_request(repo: RepoRef, message: &str, amend: bool, signoff: bool) -> GitCommitRequest {
    request_commit(repo, message.to_owned(), Vec::new(), amend, signoff)
}

#[cfg(test)]
mod tests {
    use dirigent_types::ProjectId;
    use serde_json::{Value, json};

    use super::{build_request, can_commit, subject_hint};
    use dirigent_protocol::api::RepoRef;

    fn project() -> RepoRef {
        RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
    }

    #[test]
    fn can_commit_needs_a_message_and_staged_files_or_amend() {
        assert!(!can_commit("", 3, false), "empty message");
        assert!(!can_commit("x", 0, false), "nothing staged, no amend");
        assert!(can_commit("x", 0, true), "amend without staged files");
        assert!(!can_commit("  ", 3, false), "blank message");
        assert!(can_commit("x", 1, false));
    }

    #[test]
    fn subject_hint_flags_more_than_seventy_two_characters() {
        let long = "a".repeat(73);
        assert_eq!(subject_hint(&long), super::SubjectHint { len: 73, too_long: true });
        let exact = "a".repeat(72);
        assert!(!subject_hint(&exact).too_long);
        assert_eq!(subject_hint("first\nsecond line is long").len, 5, "only the subject counts");
    }

    #[test]
    fn build_request_matches_the_golden_body() {
        let body: Value = serde_json::to_value(build_request(project(), "fix: x", true, true)).expect("json");
        assert_eq!(body["message"], json!("fix: x"));
        assert_eq!(body["paths"], json!([]));
        assert_eq!(body["amend"], json!(true));
        assert_eq!(body["signoff"], json!(true));
        assert_eq!(body["allow_empty"], json!(false));
    }
}
