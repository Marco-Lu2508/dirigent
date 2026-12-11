//! The Changes tab: grouped changed files, the diff of the selected file with hunk actions, and the commit box.
//! The pure rules are in `vm`; the components are in `tab`; this root holds the async actions that call the API
//! wrappers of `git/api.rs` and then reload the selected diff.

#![allow(dead_code)] // Helpers are used by the component and by the native tests.

mod tab;
#[cfg(test)]
mod tests;
mod vm;

pub use tab::ChangesTab;

use dirigent_protocol::api::RepoRef;
use dirigent_protocol::routes;
use dirigent_types::{DiffScope, FileDiff};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::api;
use super::state::Selection;
use crate::app::Ctx;

/// A discard waiting for the user's confirmation: the paths it covers and the server's preview of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDiscard {
    /// Paths the discard covers.
    pub paths: Vec<String>,
    /// True when the discard includes untracked files.
    pub include_untracked: bool,
    /// Tracked files the preview lists.
    pub files: Vec<String>,
    /// Untracked files the preview lists.
    pub untracked: Vec<String>,
}

/// The repository of the Changes tab, if one is selected.
fn repo(ctx: Ctx) -> Option<RepoRef> {
    ctx.state.with_untracked(|s| s.git.repo.clone())
}

/// Loads the diff of the selected file again, so the pane shows the state after an action.
async fn reload_selection(ctx: Ctx, repo: RepoRef) {
    if let Some(selection) = ctx.state.with_untracked(|s| s.git.selection.clone()) {
        api::load_diff(ctx, repo, selection).await;
    }
}

/// Selects a file of the list and loads its diff.
pub fn select(ctx: Ctx, selection: Selection) {
    let Some(repo) = repo(ctx) else { return };
    ctx.state.update(|s| s.git.selection = Some(selection.clone()));
    spawn_local(async move { api::load_diff(ctx, repo, selection).await });
}

/// Stages whole files, then reloads the selected diff.
pub fn stage(ctx: Ctx, paths: Vec<String>) {
    let Some(repo) = repo(ctx) else { return };
    spawn_local(async move {
        if api::stage(ctx, repo.clone(), paths).await.is_ok() {
            reload_selection(ctx, repo).await;
        }
    });
}

/// Unstages whole files, then reloads the selected diff.
pub fn unstage(ctx: Ctx, paths: Vec<String>) {
    let Some(repo) = repo(ctx) else { return };
    spawn_local(async move {
        if api::unstage(ctx, repo.clone(), paths).await.is_ok() {
            reload_selection(ctx, repo).await;
        }
    });
}

/// Appends whole files to `.gitignore`, then reloads the selected diff.
pub fn ignore(ctx: Ctx, paths: Vec<String>) {
    let Some(repo) = repo(ctx) else { return };
    spawn_local(async move {
        if api::ignore(ctx, repo.clone(), paths).await.is_ok() {
            reload_selection(ctx, repo).await;
        }
    });
}

/// Asks the server what a discard would revert; the answer goes to `pending` for the confirmation dialog.
pub fn discard_preview(
    ctx: Ctx,
    paths: Vec<String>,
    include_untracked: bool,
    pending: leptos::prelude::RwSignal<Option<PendingDiscard>>,
) {
    let Some(repo) = repo(ctx) else { return };
    spawn_local(async move {
        if let Ok(preview) = api::discard(ctx, repo, paths.clone(), include_untracked, false).await {
            pending.set(Some(PendingDiscard {
                paths,
                include_untracked,
                files: preview.files,
                untracked: preview.untracked,
            }));
        }
    });
}

/// Performs a discard the user confirmed, then reloads the selected diff.
pub fn discard_confirm(ctx: Ctx, pending: PendingDiscard) {
    let Some(repo) = repo(ctx) else { return };
    spawn_local(async move {
        if api::discard(ctx, repo.clone(), pending.paths, pending.include_untracked, true).await.is_ok() {
            reload_selection(ctx, repo).await;
        }
    });
}

/// A hunk discard waiting for the user's confirmation: the diff it was seen in and the hunk number.
/// The server refuses a discard without `confirm: true` (409), so the button only opens this dialog;
/// confirming sends the confirmed request (audit 06 F05).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingHunkDiscard {
    /// The diff the hunk was shown in (its token guards against a moved-on diff).
    pub file: FileDiff,
    /// The scope the diff was shown with.
    pub scope: DiffScope,
    /// The hunk to discard.
    pub hunk: u32,
}

/// Stages, unstages or discards one hunk of `file`, shown in `scope`, then reloads the selected diff.
/// `path` is the route of the action (`git/stage-hunks`, `git/unstage-hunks` or `git/discard-hunks`);
/// `confirm` is true only for a discard the user confirmed in the dialog.
pub fn hunk_action(ctx: Ctx, path: &'static str, file: FileDiff, scope: DiffScope, hunk: u32, confirm: bool) {
    let Some(repo) = repo(ctx) else { return };
    spawn_local(async move {
        let _ = api::hunks(ctx, path, repo.clone(), scope, &file, vec![hunk], confirm).await;
        reload_selection(ctx, repo).await;
    });
}

/// Performs a hunk discard the user confirmed, then reloads the selected diff.
pub fn discard_hunk_confirmed(ctx: Ctx, pending: PendingHunkDiscard) {
    hunk_action(ctx, routes::GIT_DISCARD_HUNKS, pending.file, pending.scope, pending.hunk, true);
}
