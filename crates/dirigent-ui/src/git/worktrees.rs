//! The Worktrees tab and the worktree switcher of the composer. The pure rules are in `vm` and the request builders are
//! checked against golden JSON; the components are in `tab`, `tab_view` and `switcher`.

#![allow(dead_code)] // The helpers are shared by the components and the golden tests.

mod switcher;
mod tab;
mod tab_view;
#[cfg(test)]
mod tests;

pub use switcher::WorktreeSwitcher;
pub use tab_view::WorktreesTab;

use dirigent_protocol::api::{
    GitRepoRequest, GitWorktreeAddRequest, GitWorktreeRef, GitWorktreeRemoveRequest,
    GitWorktreeRemoveResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::{AgentId, ProjectId, ProjectInfo, WorktreeInfo, WorktreeList};
use leptos::prelude::*;

use crate::api::{CommandError, post};
use crate::app::Ctx;

/// Pure rules of the tab and the switcher; no signals or browser calls.
pub(crate) mod vm {
    use dirigent_types::{ProjectId, WorktreeInfo};

    /// One action a worktree row offers.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WtAction {
        /// Register the worktree as a project.
        Open,
        /// Select the worktree as the active repository.
        Switch,
        /// Remove the worktree.
        Remove,
    }

    /// What choosing a worktree in the switcher needs first.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SwitchPlan {
        /// The worktree is not registered as a project yet.
        pub needs_open: bool,
        /// The worktree belongs to the project of the open session.
        pub same_project: bool,
    }

    /// Label of a worktree: its branch, or `(detached) <short oid>`; the main tree gets a `(main)` suffix.
    #[must_use]
    pub fn label(w: &WorktreeInfo) -> String {
        let base = match (&w.branch, w.detached) {
            (Some(branch), false) => branch.clone(),
            _ => match &w.oid {
                Some(oid) => format!("(detached) {}", oid.chars().take(7).collect::<String>()),
                None => "(detached)".to_owned(),
            },
        };
        if w.main { format!("{base} (main)") } else { base }
    }

    /// Actions of a worktree row: `Open` when it is unregistered, `Switch`, and `Remove` unless it is the main or a
    /// locked tree.
    #[must_use]
    pub fn row_actions(w: &WorktreeInfo) -> Vec<WtAction> {
        let mut actions = Vec::new();
        if w.project_id.is_none() {
            actions.push(WtAction::Open);
        }
        actions.push(WtAction::Switch);
        if !w.main && !w.locked {
            actions.push(WtAction::Remove);
        }
        actions
    }

    /// Plan for choosing `w` while the open session belongs to `current_project`.
    #[must_use]
    pub fn switch_plan(w: &WorktreeInfo, current_project: Option<&ProjectId>) -> SwitchPlan {
        SwitchPlan {
            needs_open: w.project_id.is_none(),
            same_project: matches!((&w.project_id, current_project), (Some(a), Some(b)) if a == b),
        }
    }

    /// Longest folder name kept, as in `dirigent-git`'s `default_worktree_dir`.
    const MAX_SLUG: usize = 60;

    /// Folder name for a branch. The rule is the one of `dirigent-git`'s `default_worktree_dir`. The expected values
    /// are the table of GIT12 test 5; a change here needs the same change there.
    #[must_use]
    pub fn slug(branch: &str) -> String {
        let mut clean = String::new();
        for c in branch.chars() {
            let keep = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
            let mapped = if keep { c } else { '-' };
            if mapped == '-' && clean.ends_with('-') {
                continue;
            }
            clean.push(mapped);
        }
        let trimmed = clean.trim_start_matches(['.', '-']);
        let cut: String = trimmed.chars().take(MAX_SLUG).collect();
        if cut.is_empty() { "wt".to_owned() } else { cut }
    }

    /// Early check of a branch name for the add dialog. It copies `branches::valid_new_name` and does not import it,
    /// so GIT29 and GIT30 stay independent.
    ///
    /// # Errors
    ///
    /// Returns the message to show when the name is refused.
    pub fn add_valid(branch: &str, _new_branch: bool) -> Result<(), &'static str> {
        if branch.is_empty() {
            return Err("Enter a branch name.");
        }
        if branch.starts_with('-') {
            return Err("A branch name cannot start with '-'.");
        }
        if branch.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("A branch name cannot contain spaces or control characters.");
        }
        if branch.contains("..") || branch.contains("@{") || branch.contains("//") {
            return Err("A branch name cannot contain '..', '@{' or '//'.");
        }
        Ok(())
    }
}

/// Body of `git/worktrees`.
#[must_use]
pub fn request_list(repo: RepoRef) -> GitRepoRequest {
    GitRepoRequest { repo }
}

/// Body of `git/worktree/add`. `start` is `None` for `HEAD`, `path` is `None` for the default folder.
#[must_use]
pub fn request_add(
    repo: RepoRef,
    branch: String,
    new_branch: bool,
    start: Option<String>,
    path: Option<String>,
) -> GitWorktreeAddRequest {
    GitWorktreeAddRequest { repo, branch, new_branch, start, path }
}

/// Body of `git/worktree/open`.
#[must_use]
pub fn request_open(repo: RepoRef, path: String) -> GitWorktreeRef {
    GitWorktreeRef { repo, path }
}

/// Body of `git/worktree/remove`. `confirm` false asks for the preview only.
#[must_use]
pub fn request_remove(repo: RepoRef, path: String, force: bool, confirm: bool) -> GitWorktreeRemoveRequest {
    GitWorktreeRemoveRequest { repo, path, force, confirm }
}

fn csrf(ctx: Ctx) -> String {
    ctx.csrf.get_untracked()
}

/// Stores a failure in the error banner and passes the answer through.
fn track<T>(ctx: Ctx, result: Result<T, CommandError>) -> Result<T, CommandError> {
    match &result {
        Ok(_) => ctx.error.set(None),
        Err(err) => ctx.error.set(Some(err.message.clone())),
    }
    result
}

/// Lists the worktrees of `repo`.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn list(ctx: Ctx, repo: RepoRef) -> Result<Vec<WorktreeInfo>, CommandError> {
    let token = csrf(ctx);
    let found: WorktreeList =
        track(ctx, post(routes::GIT_WORKTREES, Some(&token), &request_list(repo)).await)?;
    Ok(found.worktrees)
}

/// Registers the worktree at `path` as a project, adds it to the project list and returns it.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn open_project(ctx: Ctx, repo: RepoRef, path: String) -> Result<ProjectInfo, CommandError> {
    let token = csrf(ctx);
    let project: ProjectInfo =
        track(ctx, post(routes::GIT_WORKTREE_OPEN, Some(&token), &request_open(repo, path)).await)?;
    let known = project.clone();
    ctx.state.update(move |s| {
        s.projects.retain(|p| p.id != known.id);
        s.projects.push(known);
        s.projects.sort_by_key(|p| p.sort_order);
    });
    Ok(project)
}

/// Lists the worktrees of `repo` without touching the banner: the switcher hides itself on failure.
///
/// # Errors
///
/// Returns the server's error; the caller decides what to show.
pub async fn fetch(ctx: Ctx, repo: RepoRef) -> Result<Vec<WorktreeInfo>, CommandError> {
    let token = csrf(ctx);
    let found: WorktreeList = post(routes::GIT_WORKTREES, Some(&token), &request_list(repo)).await?;
    Ok(found.worktrees)
}

/// Adds a worktree and returns it.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn add(ctx: Ctx, body: GitWorktreeAddRequest) -> Result<WorktreeInfo, CommandError> {
    let token = csrf(ctx);
    track(ctx, post(routes::GIT_WORKTREE_ADD, Some(&token), &body).await)
}

/// Removes the worktree at `path`; `confirm` false returns the dirty files as a preview.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn remove(
    ctx: Ctx,
    repo: RepoRef,
    path: String,
    force: bool,
    confirm: bool,
) -> Result<GitWorktreeRemoveResponse, CommandError> {
    let token = csrf(ctx);
    let body = request_remove(repo, path, force, confirm);
    track(ctx, post(routes::GIT_WORKTREE_REMOVE, Some(&token), &body).await)
}

/// The repository the git panel shows, if any.
fn current_repo(ctx: Ctx) -> Option<RepoRef> {
    ctx.state.with_untracked(|s| s.git.repo.clone())
}

/// The project and agent of the open session, when the session has a project.
fn open_session(ctx: Ctx) -> Option<(ProjectId, AgentId)> {
    ctx.state.with_untracked(|s| {
        let id = s.open.as_ref()?;
        let session = s.sessions.iter().find(|x| &x.id == id)?;
        session.project_id.clone().map(|project| (project, session.agent_id.clone()))
    })
}

/// Empty text is `None`; otherwise the trimmed text.
fn non_empty(text: &str) -> Option<String> {
    let trimmed = text.trim().to_owned();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Makes `id` the repository the git panel shows.
fn select_project(ctx: Ctx, id: ProjectId) {
    ctx.state.update(|s| s.git.select_repo(Some(RepoRef::Project { project_id: id, worktree: None })));
}
