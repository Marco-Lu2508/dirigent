//! The Log tab: a windowed commit list with an author filter and a path filter, paging with "Load more", the files and
//! the read-only diff of the clicked commit, and the reset entry. Pure rules are in `vm`; the components are in `view`.

#[cfg(test)]
mod tests;
mod view;
mod vm;

pub use view::LogTab;

use dirigent_protocol::api::{GitLogRequest, GitResetResponse, RepoRef, ResetMode};
use dirigent_protocol::routes;
use dirigent_types::{CommitInfo, DiffFiles, DiffScope, FileDiff, LogPage};
use leptos::prelude::*;

use crate::api::post;
use crate::app::Ctx;
use crate::git::api::{capture_trust, pending_op, request_diff_file};

/// Everything the Log tab shows. Signals are copied freely; the data lives in them.
#[derive(Clone, Copy)]
pub(crate) struct LogState {
    /// Commits loaded so far, newest first.
    pub commits: RwSignal<Vec<CommitInfo>>,
    /// True when the server reported more commits.
    pub has_more: RwSignal<bool>,
    /// Author filter text.
    pub author: RwSignal<String>,
    /// Path filter text.
    pub path: RwSignal<String>,
    /// Counts the filter edits; a debounced load runs only when no later edit happened.
    pub generation: RwSignal<u32>,
    /// Commit whose files are shown.
    pub selected: RwSignal<Option<String>>,
    /// Files of `selected`.
    pub files: RwSignal<Option<DiffFiles>>,
    /// Path of the file shown read-only.
    pub file: RwSignal<Option<String>>,
    /// Diff of `file`.
    pub diff: RwSignal<Option<FileDiff>>,
    /// Reset waiting for the dialog's confirmation.
    pub reset: RwSignal<Option<PendingReset>>,
    /// Error text of the tab.
    pub error: RwSignal<Option<String>>,
}

/// A reset whose preview the dialog shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingReset {
    /// Revision to reset to.
    pub rev: String,
    /// Reset mode.
    pub mode: ResetMode,
    /// Preview lines: lost files, then lost commits.
    pub items: Vec<String>,
}

impl LogState {
    /// Empty state with every signal at its initial value.
    pub(crate) fn new() -> Self {
        Self {
            commits: RwSignal::new(Vec::new()),
            has_more: RwSignal::new(false),
            author: RwSignal::new(String::new()),
            path: RwSignal::new(String::new()),
            generation: RwSignal::new(0),
            selected: RwSignal::new(None),
            files: RwSignal::new(None),
            file: RwSignal::new(None),
            diff: RwSignal::new(None),
            reset: RwSignal::new(None),
            error: RwSignal::new(None),
        }
    }
}

/// The repository the panel works on, if one is selected.
fn repo_of(ctx: Ctx) -> Option<RepoRef> {
    ctx.state.with_untracked(|s| s.git.repo.clone())
}

/// Trimmed text, or `None` when it is empty.
fn text_or_none(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Loads the first page (`append == false`) or the next one, with the current filters.
pub(crate) async fn load_page(ctx: Ctx, state: LogState, append: bool) {
    let Some(repo) = repo_of(ctx) else { return };
    let offset = if append { vm::next_offset(state.commits.with_untracked(Vec::len)) } else { 0 };
    let body = vm::build_log(
        repo,
        text_or_none(&state.path.get_untracked()),
        text_or_none(&state.author.get_untracked()),
        offset,
    );
    let csrf = ctx.csrf.get_untracked();
    match post::<GitLogRequest, LogPage>(routes::GIT_LOG, Some(&csrf), &body).await {
        Ok(page) => {
            state.error.set(None);
            state.has_more.set(page.has_more);
            if append {
                state.commits.update(|c| c.extend(page.commits));
            } else {
                state.commits.set(page.commits);
            }
        }
        Err(err) => state.error.set(Some(err.message)),
    }
}

/// Shows the files of a commit and clears the file shown before.
pub(crate) async fn select_commit(ctx: Ctx, state: LogState, rev: String) {
    let Some(repo) = repo_of(ctx) else { return };
    state.selected.set(Some(rev.clone()));
    state.file.set(None);
    state.diff.set(None);
    state.files.set(None);
    let body = vm::build_commit_files(repo, rev.clone());
    let csrf = ctx.csrf.get_untracked();
    match post::<_, DiffFiles>(routes::GIT_COMMIT_FILES, Some(&csrf), &body).await {
        Ok(files) if state.selected.get_untracked().as_deref() == Some(rev.as_str()) => {
            state.files.set(Some(files));
        }
        Ok(_) => {}
        Err(err) => state.error.set(Some(err.message)),
    }
}

/// Reads the diff of one file of a commit. Read-only: no hunk actions.
pub(crate) async fn show_file(ctx: Ctx, state: LogState, rev: String, path: String) {
    let Some(repo) = repo_of(ctx) else { return };
    state.file.set(Some(path.clone()));
    let body = request_diff_file(repo, DiffScope::Commit { rev }, path.clone());
    let csrf = ctx.csrf.get_untracked();
    match post::<_, FileDiff>(routes::GIT_DIFF_FILE, Some(&csrf), &body).await {
        Ok(file) if state.file.get_untracked().as_deref() == Some(path.as_str()) => {
            state.diff.set(Some(file));
        }
        Ok(_) => {}
        Err(err) => state.error.set(Some(err.message)),
    }
}

/// Asks the server for the preview of a reset (`confirm: false`) and opens the dialog with it.
pub(crate) async fn preview_reset(ctx: Ctx, state: LogState, rev: String, mode: ResetMode) {
    let Some(repo) = repo_of(ctx) else { return };
    let body = vm::build_reset(repo, rev.clone(), mode, false);
    let csrf = ctx.csrf.get_untracked();
    match post::<_, GitResetResponse>(routes::GIT_RESET, Some(&csrf), &body).await {
        Ok(preview) => {
            let items = preview
                .lost_files
                .into_iter()
                .chain(preview.lost_commits.iter().map(|c| format!("{} {}", vm::short(&c.oid), c.subject)))
                .collect();
            state.reset.set(Some(PendingReset { rev, mode, items }));
        }
        Err(err) => {
            if !capture_trust(ctx, &err, None) {
                state.error.set(Some(err.message));
            }
        }
    }
}

/// Performs the reset the dialog showed. `confirm` is true only for a hard reset.
pub(crate) async fn run_reset(ctx: Ctx, state: LogState, pending: PendingReset) {
    let Some(repo) = repo_of(ctx) else { return };
    let confirm = pending.mode == ResetMode::Hard;
    let body = vm::build_reset(repo, pending.rev, pending.mode, confirm);
    state.reset.set(None);
    let csrf = ctx.csrf.get_untracked();
    match post::<_, GitResetResponse>(routes::GIT_RESET, Some(&csrf), &body).await {
        Ok(done) => {
            state.error.set(None);
            if let Some(status) = done.status {
                ctx.state.update(|s| s.git.set_status(status));
            }
            load_page(ctx, state, false).await;
        }
        Err(err) => {
            if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_RESET, &body))) {
                state.error.set(Some(err.message));
            }
        }
    }
}
