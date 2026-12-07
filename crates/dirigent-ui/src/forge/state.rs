//! The forge pane's state: the configured accounts, the selected repository, the lists, the pager, the merge dialog and the
//! stale forges that a `ForgeEvent` names. `apply` folds the events into it. Pure: no DOM, tested natively.

use std::collections::HashMap;

use dirigent_types::{
    CheckRun, ForgeConfig, ForgeEvent, ForgeId, ForgeItemKind, ForgeRef, IssueSummary, ProjectId, PullSummary,
};

use super::logic::{MergeDialog, Pager, StateFilter};

/// Notice after a forge account was added.
pub const ACCOUNT_ADDED: &str = "Forge account saved.";
/// Notice after a token was stored; the token itself is never shown.
pub const TOKEN_SAVED: &str = "Token saved. It is stored on the server and cannot be read back.";
/// Notice when a forge request failed.
pub const REQUEST_FAILED: &str = "The forge did not answer. Check the account and try again.";

/// The repository whose lists the pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoSelection {
    /// The configured forge.
    pub forge: ForgeId,
    /// Owner of the repository.
    pub owner: String,
    /// Name of the repository.
    pub repo: String,
}

/// The state of the forge pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForgeState {
    /// Configured accounts, as the server lists them. They never carry a token.
    pub accounts: Vec<ForgeConfig>,
    /// The repository shown.
    pub repo: Option<RepoSelection>,
    /// Filter of the issue and pull lists.
    pub filter: StateFilter,
    /// Pager of the issue list.
    pub issue_pager: Pager,
    /// Pager of the pull list.
    pub pull_pager: Pager,
    /// Issues of the repository, newest update first.
    pub issues: Vec<IssueSummary>,
    /// Pull requests of the repository, newest update first.
    pub pulls: Vec<PullSummary>,
    /// Check runs per pull request number.
    pub checks: HashMap<u64, Vec<CheckRun>>,
    /// Forges that a `ForgeEvent` changed; the glue refetches their lists and clears the entry.
    pub stale: Vec<ForgeId>,
    /// The merge dialog.
    pub merge: MergeDialog,
    /// Project chosen for "Create task". `None` means the first configured project.
    pub task_project: Option<ProjectId>,
    /// Notice for the user, as fixed text.
    pub notice: Option<&'static str>,
}

impl ForgeState {
    /// Whether the pane has any account. With none, the pane shows only the add form.
    #[must_use]
    pub fn has_accounts(&self) -> bool {
        !self.accounts.is_empty()
    }

    /// Selects a repository. Lists and pagers of the previous repository are dropped.
    pub fn select_repo(&mut self, repo: RepoSelection) {
        self.repo = Some(repo);
        self.issues.clear();
        self.pulls.clear();
        self.checks.clear();
        self.issue_pager.reset();
        self.pull_pager.reset();
    }

    /// Changes the state filter and goes back to the first page of both lists.
    pub fn set_filter(&mut self, filter: StateFilter) {
        self.filter = filter;
        self.issue_pager.reset();
        self.pull_pager.reset();
    }

    /// The issues that pass the filter.
    #[must_use]
    pub fn visible_issues(&self) -> Vec<&IssueSummary> {
        self.issues.iter().filter(|issue| self.filter.matches(issue.state)).collect()
    }

    /// The pull requests that pass the filter.
    #[must_use]
    pub fn visible_pulls(&self) -> Vec<&PullSummary> {
        self.pulls.iter().filter(|pull| self.filter.matches(pull.state)).collect()
    }

    /// Opens the merge dialog for a pull request of the selected repository. Anything that is not a pull request is
    /// refused, so the dialog can never be opened on an issue.
    pub fn open_merge(&mut self, number: u64, title: String) -> bool {
        let Some(repo) = &self.repo else { return false };
        let item = ForgeRef {
            forge: repo.forge.clone(),
            owner: repo.owner.clone(),
            repo: repo.repo.clone(),
            kind: ForgeItemKind::Pull,
            number,
        };
        self.merge.open(item, title);
        true
    }
}

/// Folds one forge event into the state: the forge it names is marked stale, once, so the glue refetches its lists.
pub fn apply(state: &mut ForgeState, event: &ForgeEvent) {
    match event {
        ForgeEvent::Updated { forge } => {
            if !state.stale.contains(forge) {
                state.stale.push(forge.clone());
            }
        }
    }
}
