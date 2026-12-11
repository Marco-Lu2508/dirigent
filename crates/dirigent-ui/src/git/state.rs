//! State of the Git panel and its pure reducers. No browser calls live here, so every rule is tested natively.

#![allow(dead_code)] // Groups and selection feed the tab tasks (GIT27 to GIT30).

use dirigent_protocol::api::RepoRef;
use dirigent_types::{DiffScope, FileDiff, GitEvent, RepoStatus, StatusEntry};

use crate::state::Action;

/// The tabs of the Git panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GitTab {
    /// Changed files and the commit box.
    #[default]
    Changes,
    /// Commit history.
    Log,
    /// Local and remote branches.
    Branches,
    /// Stashes.
    Stash,
    /// Linked worktrees.
    Worktrees,
}

/// The state of one request the panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Load<T> {
    /// Nothing requested.
    Idle,
    /// The request is in flight.
    Loading,
    /// The request succeeded.
    Ready(T),
    /// The request failed; the text is shown to the user.
    Failed(String),
}

// Manual impl: `derive(Default)` would require `T: Default`, which `FileDiff` does not implement.
#[allow(clippy::derivable_impls)]
impl<T> Default for Load<T> {
    fn default() -> Self {
        Self::Idle
    }
}

/// The file the diff view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// What the diff compares: the work tree, the index, a commit, a stash.
    pub scope: DiffScope,
    /// Path of the file, relative to the repository root.
    pub path: String,
}

/// Changed entries sorted into the lists of the Changes tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Groups {
    /// Entries with a conflict.
    pub conflicts: Vec<StatusEntry>,
    /// Entries with a change in the index.
    pub staged: Vec<StatusEntry>,
    /// Entries with a change in the work tree.
    pub unstaged: Vec<StatusEntry>,
    /// Files git does not track yet.
    pub untracked: Vec<StatusEntry>,
}

/// Everything the Git panel shows. Changed only through the methods of this type and the API wrappers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitState {
    /// The repository the panel works on.
    pub repo: Option<RepoRef>,
    /// The last status received for `repo`.
    pub status: Option<RepoStatus>,
    /// The active tab.
    pub tab: GitTab,
    /// The file shown in the diff view.
    pub selection: Option<Selection>,
    /// The diff of `selection`.
    pub diff: Load<FileDiff>,
    /// The conflicted path open in the merge editor, when the editor is shown.
    pub merge_path: Option<String>,
    /// True when the status must be fetched again before it is trusted.
    pub stale: bool,
    /// Number of git requests in flight.
    pub busy: u32,
    /// Highest repository revision seen in an event or in a status.
    pub seen_revision: u64,
    /// Short message about the last operation, shown in the banner.
    pub notice: Option<String>,
    /// The server's trust refusal, while the "Trust repository" offer is shown.
    pub trust_needed: Option<String>,
    /// The refused operation to send again after trusting (see `trust_logic`).
    pub pending_op: Option<crate::git::trust_logic::PendingGitOp>,
}

impl GitState {
    /// Applies a git event. Events of another repository are ignored; without a loaded status every event counts.
    /// A higher revision marks the status stale.
    pub fn apply_event(&mut self, event: &GitEvent) -> Action {
        let GitEvent::Changed { root, revision, .. } = event;
        if self.status.as_ref().is_some_and(|status| &status.root != root) {
            return Action::None;
        }
        if *revision > self.seen_revision {
            self.seen_revision = *revision;
            self.stale = true;
        }
        Action::None
    }

    /// Stores a status received from the server and clears the stale mark.
    pub fn set_status(&mut self, status: RepoStatus) {
        self.seen_revision = status.revision;
        self.stale = false;
        self.status = Some(status);
    }

    /// Number of changed entries of the selected repository; `0` without a status.
    #[must_use]
    pub fn changed_count(&self) -> usize {
        self.status.as_ref().map_or(0, |status| status.entries.len())
    }

    /// Sorts the changed entries into the four lists of the Changes tab.
    ///
    /// Conflicted entries go only to `conflicts`, untracked entries only to `untracked`. Any other entry is in
    /// `staged` when it has an index change and in `unstaged` when it has a work-tree change, so an entry with both
    /// is in both lists.
    #[must_use]
    pub fn groups(&self) -> Groups {
        let mut groups = Groups::default();
        let Some(status) = &self.status else {
            return groups;
        };
        for entry in &status.entries {
            if entry.conflict.is_some() {
                groups.conflicts.push(entry.clone());
            } else if entry.untracked {
                groups.untracked.push(entry.clone());
            } else {
                if entry.index.is_some() {
                    groups.staged.push(entry.clone());
                }
                if entry.worktree.is_some() {
                    groups.unstaged.push(entry.clone());
                }
            }
        }
        groups
    }

    /// Points the panel at another repository. A different repository drops the status and the selection.
    pub fn select_repo(&mut self, repo: Option<RepoRef>) {
        if self.repo == repo {
            return;
        }
        self.repo = repo;
        self.status = None;
        self.selection = None;
        self.diff = Load::Idle;
        self.merge_path = None;
        self.seen_revision = 0;
        self.stale = true;
        self.trust_needed = None;
        self.pending_op = None;
    }

    /// Records a trust refusal: the offer stays until the user trusts the repository (replaying `op`) or
    /// dismisses it ([`Self::clear_trust`]).
    pub fn note_trust(&mut self, message: String, op: Option<crate::git::trust_logic::PendingGitOp>) {
        self.trust_needed = Some(message);
        self.pending_op = op;
    }

    /// Drops the trust offer and the remembered operation without replaying it.
    pub fn clear_trust(&mut self) {
        self.trust_needed = None;
        self.pending_op = None;
    }

    /// Counts a request as started.
    pub fn begin(&mut self) {
        self.busy = self.busy.saturating_add(1);
    }

    /// Counts a request as finished.
    pub fn end(&mut self) {
        self.busy = self.busy.saturating_sub(1);
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{ConflictKind, FileStatus, GitEvent, HeadInfo, RepoStatus, StatusEntry};

    use super::{GitState, Groups};
    use crate::state::Action;

    fn entry(path: &str, index: Option<FileStatus>, worktree: Option<FileStatus>) -> StatusEntry {
        StatusEntry {
            path: path.to_owned(),
            orig_path: None,
            index,
            worktree,
            conflict: None,
            untracked: false,
        }
    }

    fn status(root: &str, revision: u64, entries: Vec<StatusEntry>) -> RepoStatus {
        RepoStatus {
            root: root.to_owned(),
            head: HeadInfo {
                branch: Some("main".to_owned()),
                oid: None,
                detached: false,
                unborn: false,
                upstream: None,
                ahead: None,
                behind: None,
            },
            entries,
            operation: None,
            truncated: false,
            revision,
        }
    }

    fn changed(root: &str, revision: u64) -> GitEvent {
        GitEvent::Changed {
            root: root.to_owned(),
            head: false,
            index: true,
            refs: false,
            operation: false,
            revision,
        }
    }

    #[test]
    fn groups_put_each_kind_of_entry_in_the_right_lists() {
        let mut conflicted = entry("c.rs", None, None);
        conflicted.conflict = Some(ConflictKind::BothModified);
        let mut untracked = entry("u.rs", None, None);
        untracked.untracked = true;
        let state = GitState {
            status: Some(status(
                "/r",
                1,
                vec![
                    entry("unstaged.rs", None, Some(FileStatus::Modified)),
                    entry("staged.rs", Some(FileStatus::Added), None),
                    entry("both.rs", Some(FileStatus::Modified), Some(FileStatus::Modified)),
                    untracked,
                    conflicted,
                ],
            )),
            ..GitState::default()
        };
        let groups: Groups = state.groups();
        let paths =
            |list: &[dirigent_types::StatusEntry]| list.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&groups.conflicts), vec!["c.rs"]);
        assert_eq!(paths(&groups.untracked), vec!["u.rs"]);
        assert_eq!(paths(&groups.staged), vec!["staged.rs", "both.rs"]);
        assert_eq!(paths(&groups.unstaged), vec!["unstaged.rs", "both.rs"]);
        assert_eq!(state.changed_count(), 5);
    }

    #[test]
    fn apply_event_sets_stale_only_for_a_higher_revision() {
        let mut state = GitState { status: Some(status("/r", 3, Vec::new())), ..GitState::default() };
        state.seen_revision = 3;
        assert_eq!(state.apply_event(&changed("/r", 3)), Action::None);
        assert!(!state.stale, "same revision must not mark stale");
        assert_eq!(state.apply_event(&changed("/r", 4)), Action::None);
        assert!(state.stale, "higher revision must mark stale");
    }

    #[test]
    fn apply_event_ignores_another_root() {
        let mut state = GitState { status: Some(status("/r", 1, Vec::new())), ..GitState::default() };
        state.seen_revision = 1;
        state.apply_event(&changed("/other", 9));
        assert!(!state.stale);
        assert_eq!(state.seen_revision, 1);
    }
}
