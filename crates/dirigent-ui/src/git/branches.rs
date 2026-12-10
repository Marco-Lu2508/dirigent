//! The Branches tab: local and remote branches, create, checkout and delete. The pure rules are in `vm`, the request
//! builders are checked against golden JSON, the state and actions are in `tab` and the views in `view`.

#![allow(dead_code)] // The helpers are shared by the view and the golden tests.

mod tab;
#[cfg(test)]
mod tests;
mod view;

pub use view::BranchesTab;

use dirigent_protocol::api::{
    GitBranchDeleteRequest, GitMergeRequest, GitRebaseRequest, GitRepoRequest, RepoRef,
};

/// Pure rules of the tab; no signals or browser calls.
pub(crate) mod vm {
    use dirigent_types::{BranchInfo, BranchList};

    /// One action a branch row offers.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum BranchAction {
        /// Switch to the branch.
        Checkout,
        /// Merge the branch into the current branch (`GIT_MERGE`).
        Merge,
        /// Rebase the current branch onto this branch (`GIT_REBASE`).
        Rebase,
        /// Show the worktree that has the branch checked out.
        OpenWorktree,
        /// Delete the local branch.
        Delete,
    }

    /// A titled group of branch rows.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Section {
        /// `Local` or `Remote`.
        pub title: &'static str,
        /// The rows of the group.
        pub branches: Vec<BranchInfo>,
    }

    /// Longest branch name in bytes, as the server checks it.
    const MAX_NAME_BYTES: usize = 200;

    /// Early check of a new branch name. It mirrors the server rule for quick feedback only; the server stays
    /// authoritative.
    ///
    /// # Errors
    ///
    /// Returns the message to show when the name is refused.
    // Git compares ref suffixes case-sensitively, so `.lock` is matched exactly, as the server does.
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    pub fn valid_new_name(name: &str) -> Result<(), &'static str> {
        if name.is_empty() {
            return Err("Enter a branch name.");
        }
        if name.len() > MAX_NAME_BYTES {
            return Err("A branch name can be at most 200 bytes.");
        }
        if name.starts_with('-') || name.starts_with('.') {
            return Err("A branch name cannot start with '-' or '.'.");
        }
        if name.chars().any(|c| matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\') || c.is_control())
        {
            return Err("A branch name cannot contain spaces, control characters or any of ~^:?*[\\.");
        }
        if name.contains("..") || name.contains("@{") {
            return Err("A branch name cannot contain '..' or '@{'.");
        }
        if name.ends_with('/') || name.ends_with(".lock") {
            return Err("A branch name cannot end with '/' or '.lock'.");
        }
        Ok(())
    }

    /// Local branches with the current one first, then the remote branches. Both groups are always present.
    #[must_use]
    pub fn sections(list: &BranchList) -> Vec<Section> {
        let mut local = list.local.clone();
        local.sort_by_key(|b| !(b.current || list.current.as_deref() == Some(b.name.as_str())));
        vec![
            Section { title: "Local", branches: local },
            Section { title: "Remote", branches: list.remote.clone() },
        ]
    }

    /// Actions of a local branch row. `current` is true for the branch checked out in this worktree. `Checkout`,
    /// `Merge` and `Rebase` are offered on every other branch; `OpenWorktree` when another worktree holds the
    /// branch; `Delete` unless `current` or held by a worktree.
    #[must_use]
    pub fn row_actions(b: &BranchInfo, current: bool) -> Vec<BranchAction> {
        let mut actions = Vec::new();
        if !current {
            actions.push(BranchAction::Checkout);
            actions.push(BranchAction::Merge);
            actions.push(BranchAction::Rebase);
        }
        if !current && b.worktree.is_some() {
            actions.push(BranchAction::OpenWorktree);
        }
        if !current && b.worktree.is_none() {
            actions.push(BranchAction::Delete);
        }
        actions
    }

    /// Actions of a remote row: checkout only. Deleting a remote-tracking ref is not offered here.
    #[must_use]
    pub fn remote_actions() -> Vec<BranchAction> {
        vec![BranchAction::Checkout]
    }
}

/// Body of `git/branches`.
#[must_use]
pub fn request_list(repo: RepoRef) -> GitRepoRequest {
    GitRepoRequest { repo }
}

/// Body of `git/branch/delete`. `confirm` false asks for the preview; `force` deletes unmerged commits.
#[must_use]
pub fn request_delete(repo: RepoRef, name: String, force: bool, confirm: bool) -> GitBranchDeleteRequest {
    GitBranchDeleteRequest { repo, name, force, confirm }
}

/// Body of `git/merge`: merge `rev` into `HEAD` with the defaults (fast-forward allowed, no squash).
#[must_use]
pub fn request_merge(repo: RepoRef, rev: String) -> GitMergeRequest {
    GitMergeRequest { repo, rev, no_ff: false, squash: false }
}

/// Body of `git/rebase`: rebase `HEAD` onto `onto`.
#[must_use]
pub fn request_rebase(repo: RepoRef, onto: String) -> GitRebaseRequest {
    GitRebaseRequest { repo, onto }
}
