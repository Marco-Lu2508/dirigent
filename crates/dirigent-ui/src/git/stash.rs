//! The Stash tab: stash list, push, apply, pop, drop and clear. The pure rules are in `vm`, the request builders are
//! checked against golden JSON, the state and actions are in `tab` and the views in `view`.

#![allow(dead_code)] // The helpers are shared by the view and the golden tests.

mod tab;
#[cfg(test)]
mod tests;
mod view;

pub use view::StashTab;

use dirigent_protocol::api::{
    GitConfirmRequest, GitRepoRequest, GitStashDropRequest, GitStashPushRequest, GitStashRefRequest, RepoRef,
};

/// Pure rules of the tab; no signals or browser calls.
pub(crate) mod vm {
    use dirigent_protocol::api::GitOperationResponse;
    use dirigent_types::StashEntry;

    /// Longest stash message in characters that the tab sends.
    const MAX_MESSAGE_CHARS: usize = 500;

    /// Row title of a stash entry: `stash@{n}: message`.
    #[must_use]
    pub fn title(e: &StashEntry) -> String {
        format!("stash@{{{}}}: {}", e.index, e.message)
    }

    /// True when `message` may be sent: at most 500 characters and no control characters. An empty message is
    /// allowed; `build_push` sends it as `None` so git writes its own.
    #[must_use]
    pub fn can_push(message: &str) -> bool {
        message.chars().count() <= MAX_MESSAGE_CHARS && !message.chars().any(char::is_control)
    }

    /// Text for an apply or pop that stopped with conflicts: the conflicted paths. `None` when the operation
    /// completed.
    #[must_use]
    pub fn merge_notice(resp: &GitOperationResponse) -> Option<String> {
        if resp.completed {
            return None;
        }
        if resp.conflicts.is_empty() {
            return Some(resp.message.clone());
        }
        let paths: Vec<&str> = resp.conflicts.iter().map(|c| c.path.as_str()).collect();
        Some(format!("Conflicts in: {}", paths.join(", ")))
    }
}

/// Body of `git/stash/list`.
#[must_use]
pub fn request_list(repo: RepoRef) -> GitRepoRequest {
    GitRepoRequest { repo }
}

/// Body of `git/stash/push`. An empty or blank message is sent as `None`.
#[must_use]
pub fn build_push(
    repo: RepoRef,
    message: &str,
    include_untracked: bool,
    keep_index: bool,
) -> GitStashPushRequest {
    let message = (!message.trim().is_empty()).then(|| message.to_owned());
    GitStashPushRequest { repo, message, include_untracked, keep_index }
}

/// Body of `git/stash/apply` and `git/stash/pop`.
#[must_use]
pub fn request_ref(repo: RepoRef, index: u32) -> GitStashRefRequest {
    GitStashRefRequest { repo, index }
}

/// Body of `git/stash/drop`. `confirm` false asks for the preview.
#[must_use]
pub fn request_drop(repo: RepoRef, index: u32, confirm: bool) -> GitStashDropRequest {
    GitStashDropRequest { repo, index, confirm }
}

/// Body of `git/stash/clear`. `confirm` false asks for the preview.
#[must_use]
pub fn request_clear(repo: RepoRef, confirm: bool) -> GitConfirmRequest {
    GitConfirmRequest { repo, confirm }
}
