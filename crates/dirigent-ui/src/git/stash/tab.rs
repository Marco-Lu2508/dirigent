//! State and actions of the Stash tab. The rules are in `super::vm`, the views in `view.rs`.

use dirigent_protocol::api::{
    GitConfirmRequest, GitDiffFilesRequest, GitOperationResponse, GitStashDropResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::{DiffFileEntry, DiffFiles, DiffScope, FileDiff, StashEntry, StashList};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{build_push, request_clear, request_drop, request_list, request_ref, vm};
use crate::api::post;
use crate::app::Ctx;
use crate::git::api::{capture_trust, pending_op, request_diff_file};
use crate::git::state::{GitTab, Load};

/// What the confirmation dialog is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    /// Drop the entry at this position.
    Drop(u32),
    /// Clear every entry.
    Clear,
}

/// Signals and actions of the Stash tab. Every field is `Copy`, so the view components pass it by value.
#[derive(Clone, Copy)]
pub struct TabState {
    /// The panel context.
    pub ctx: Ctx,
    /// The loaded stash list.
    pub rows: RwSignal<Load<StashList>>,
    /// The "Stash changes" dialog is open.
    pub pushing: RwSignal<bool>,
    /// Message typed in the push dialog.
    pub message: RwSignal<String>,
    /// The "Include untracked" box of the push dialog.
    pub include_untracked: RwSignal<bool>,
    /// The "Keep index" box of the push dialog.
    pub keep_index: RwSignal<bool>,
    /// Message of the push dialog when the message is refused.
    pub form_error: RwSignal<Option<String>>,
    /// Conflict text of an apply or pop that stopped.
    pub conflicts: RwSignal<Option<String>>,
    /// The confirmation dialog: what it is about.
    pub pending: RwSignal<Option<Pending>>,
    /// Lines of the confirmation preview.
    pub preview: RwSignal<Vec<String>>,
    /// The stash whose diff is shown.
    pub selected: RwSignal<Option<u32>>,
    /// Changed files of the selected stash.
    pub files: RwSignal<Load<DiffFiles>>,
    /// The file open in the diff view.
    pub file: RwSignal<Load<FileDiff>>,
}

/// The repository the git panel shows, if any.
fn current_repo(ctx: Ctx) -> Option<RepoRef> {
    ctx.state.with_untracked(|s| s.git.repo.clone())
}

/// Lines of a drop or clear preview.
fn preview_lines(entries: &[StashEntry]) -> Vec<String> {
    entries.iter().map(vm::title).collect()
}

impl TabState {
    /// Fresh state with nothing loaded.
    #[must_use]
    pub fn new(ctx: Ctx) -> Self {
        Self {
            ctx,
            rows: RwSignal::new(Load::Idle),
            pushing: RwSignal::new(false),
            message: RwSignal::new(String::new()),
            include_untracked: RwSignal::new(true),
            keep_index: RwSignal::new(false),
            form_error: RwSignal::new(None),
            conflicts: RwSignal::new(None),
            pending: RwSignal::new(None),
            preview: RwSignal::new(Vec::new()),
            selected: RwSignal::new(None),
            files: RwSignal::new(Load::Idle),
            file: RwSignal::new(Load::Idle),
        }
    }

    /// Loads the stash list of the selected repository into `rows`.
    pub fn reload(self) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let (ctx, rows) = (self.ctx, self.rows);
        rows.set(Load::Loading);
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            rows.set(
                match post::<_, StashList>(routes::GIT_STASH_LIST, Some(&token), &request_list(repo)).await {
                    Ok(list) => Load::Ready(list),
                    Err(err) => Load::Failed(err.message),
                },
            );
        });
    }

    /// Stashes the changes with the dialog's options. A message the tab cannot send is refused in the dialog.
    pub fn push(self) {
        let message = self.message.get_untracked();
        if !vm::can_push(&message) {
            self.form_error
                .set(Some("The message must be at most 500 characters without control characters.".into()));
            return;
        }
        let Some(repo) = current_repo(self.ctx) else { return };
        let body = build_push(
            repo,
            &message,
            self.include_untracked.get_untracked(),
            self.keep_index.get_untracked(),
        );
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            match post::<_, StashList>(routes::GIT_STASH_PUSH, Some(&token), &body).await {
                Ok(list) => {
                    ctx.error.set(None);
                    self.form_error.set(None);
                    self.pushing.set(false);
                    self.message.set(String::new());
                    self.rows.set(Load::Ready(list));
                    self.reload_status();
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_STASH_PUSH, &body))) {
                        self.form_error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Applies (`pop` false) or pops (`pop` true) the entry at `index`. A conflicting answer shows the files and
    /// opens the Changes tab.
    pub fn apply(self, index: u32, pop: bool) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let ctx = self.ctx;
        let path = if pop { routes::GIT_STASH_POP } else { routes::GIT_STASH_APPLY };
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let body = request_ref(repo, index);
            match post::<_, GitOperationResponse>(path, Some(&token), &body).await {
                Ok(answer) => {
                    ctx.state.update(|s| s.git.set_status(answer.status.clone()));
                    ctx.error.set(None);
                    self.conflicts.set(vm::merge_notice(&answer));
                    if !answer.completed {
                        ctx.state.update(|s| s.git.tab = GitTab::Changes);
                    }
                    self.reload();
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(path, &body))) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Loads the preview of a drop (`index`) or a clear (`None`) and opens the confirmation.
    pub fn open_confirm(self, pending: Pending) {
        let Some(repo) = current_repo(self.ctx) else { return };
        self.pending.set(Some(pending));
        self.preview.set(Vec::new());
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let result = match pending {
                Pending::Drop(index) => {
                    let body = request_drop(repo, index, false);
                    post::<_, GitStashDropResponse>(routes::GIT_STASH_DROP, Some(&token), &body).await
                }
                Pending::Clear => {
                    let body = request_clear(repo, false);
                    post::<GitConfirmRequest, GitStashDropResponse>(
                        routes::GIT_STASH_CLEAR,
                        Some(&token),
                        &body,
                    )
                    .await
                }
            };
            match result {
                Ok(answer) => self.preview.set(preview_lines(&answer.entries)),
                Err(err) => {
                    self.pending.set(None);
                    if !capture_trust(ctx, &err, None) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Runs the confirmed drop or clear, then closes the dialog and reloads the list.
    pub fn confirm(self) {
        let (Some(pending), Some(repo)) = (self.pending.get_untracked(), current_repo(self.ctx)) else {
            return;
        };
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let pending_op = match pending {
                Pending::Drop(index) => {
                    pending_op(routes::GIT_STASH_DROP, &request_drop(repo.clone(), index, true))
                }
                Pending::Clear => pending_op(routes::GIT_STASH_CLEAR, &request_clear(repo.clone(), true)),
            };
            let result = match pending {
                Pending::Drop(index) => {
                    let body = request_drop(repo, index, true);
                    post::<_, GitStashDropResponse>(routes::GIT_STASH_DROP, Some(&token), &body).await
                }
                Pending::Clear => {
                    let body = request_clear(repo, true);
                    post::<GitConfirmRequest, GitStashDropResponse>(
                        routes::GIT_STASH_CLEAR,
                        Some(&token),
                        &body,
                    )
                    .await
                }
            };
            match result {
                Ok(_) => {
                    ctx.error.set(None);
                    self.close_confirm();
                    self.selected.set(None);
                    self.reload();
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op)) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Closes the confirmation and forgets its preview.
    pub fn close_confirm(self) {
        self.pending.set(None);
        self.preview.set(Vec::new());
    }

    /// Loads the changed files of the stash at `index` and shows the list.
    pub fn show_stash(self, index: u32) {
        let Some(repo) = current_repo(self.ctx) else { return };
        self.selected.set(Some(index));
        self.file.set(Load::Idle);
        self.files.set(Load::Loading);
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let body =
                GitDiffFilesRequest { repo, scope: DiffScope::Stash { index }, ignore_whitespace: None };
            self.files.set(match post::<_, DiffFiles>(routes::GIT_DIFF_FILES, Some(&token), &body).await {
                Ok(files) => Load::Ready(files),
                Err(err) => Load::Failed(err.message),
            });
        });
    }

    /// Loads the diff of one file of the selected stash into the diff view.
    pub fn open_file(self, entry: DiffFileEntry) {
        let (Some(repo), Some(index)) = (current_repo(self.ctx), self.selected.get_untracked()) else {
            return;
        };
        self.file.set(Load::Loading);
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let body = request_diff_file(repo, DiffScope::Stash { index }, entry.path);
            self.file.set(match post::<_, FileDiff>(routes::GIT_DIFF_FILE, Some(&token), &body).await {
                Ok(file) => Load::Ready(file),
                Err(err) => Load::Failed(err.message),
            });
        });
    }

    /// Reads the status after a push, so the Changes tab does not show a stale tree.
    fn reload_status(self) {
        let ctx = self.ctx;
        spawn_local(async move {
            let _ = crate::git::api::refresh(ctx).await;
        });
    }
}
