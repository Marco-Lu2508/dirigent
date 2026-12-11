//! State and actions of the Branches tab. The rules are in `super::vm`, the views in `view.rs`.

use dirigent_protocol::api::{
    GitBranchDeleteResponse, GitCheckoutResponse, GitOperationResponse, GitStatusResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::BranchList;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{request_delete, request_list, request_merge, request_rebase, vm};
use crate::api::post;
use crate::app::Ctx;
use crate::git::api::{capture_trust, pending_op, request_branch_create, request_checkout};
use crate::git::state::Load;
use crate::git::trust_logic::is_trust_error;

/// A merge or rebase waiting for the user's confirmation (`merge` picks the route).
#[derive(Clone, PartialEq, Eq)]
pub struct PendingOp {
    /// True for a merge of `name` into the current branch, false for a rebase onto `name`.
    pub merge: bool,
    /// The branch the operation acts on.
    pub name: String,
}

/// Signals and actions of the Branches tab. Every field is `Copy`, so the view components pass it by value.
#[derive(Clone, Copy)]
pub struct TabState {
    /// The panel context.
    pub ctx: Ctx,
    /// The loaded branches.
    pub rows: RwSignal<Load<BranchList>>,
    /// Name typed in the new-branch form.
    pub name: RwSignal<String>,
    /// Start point chosen in the form; empty is `HEAD`.
    pub start: RwSignal<String>,
    /// The "Switch to it" box.
    pub switch_to: RwSignal<bool>,
    /// Message of the new-branch form.
    pub form_error: RwSignal<Option<String>>,
    /// Path of the worktree that holds a branch the user tried to check out.
    pub checked_out_in: RwSignal<Option<String>>,
    /// Checkout refused by a dirty tree: the target and the message to show.
    pub dirty: RwSignal<Option<(String, String)>>,
    /// Branch awaiting the delete confirmation.
    pub deleting: RwSignal<Option<String>>,
    /// Subjects of the commits only the branch reaches, from the delete preview.
    pub unmerged: RwSignal<Vec<String>>,
    /// The "Force delete" box.
    pub force: RwSignal<bool>,
    /// True after the server refused a delete as not fully merged; the force box appears then.
    pub needs_force: RwSignal<bool>,
    /// A merge or rebase awaiting confirmation.
    pub pending_op: RwSignal<Option<PendingOp>>,
}

/// The repository the git panel shows, if any.
fn current_repo(ctx: Ctx) -> Option<RepoRef> {
    ctx.state.with_untracked(|s| s.git.repo.clone())
}

/// Empty text is `None`; otherwise the text.
fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// Names offered as start point: every local and remote branch.
#[must_use]
pub fn start_options(rows: &Load<BranchList>) -> Vec<String> {
    match rows {
        Load::Ready(list) => list.local.iter().chain(list.remote.iter()).map(|b| b.name.clone()).collect(),
        _ => Vec::new(),
    }
}

impl TabState {
    /// Fresh state with nothing loaded.
    #[must_use]
    pub fn new(ctx: Ctx) -> Self {
        Self {
            ctx,
            rows: RwSignal::new(Load::Idle),
            name: RwSignal::new(String::new()),
            start: RwSignal::new(String::new()),
            switch_to: RwSignal::new(false),
            form_error: RwSignal::new(None),
            checked_out_in: RwSignal::new(None),
            dirty: RwSignal::new(None),
            deleting: RwSignal::new(None),
            unmerged: RwSignal::new(Vec::new()),
            force: RwSignal::new(false),
            needs_force: RwSignal::new(false),
            pending_op: RwSignal::new(None),
        }
    }

    /// Loads the branches of the selected repository into `rows`.
    pub fn reload(self) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let (ctx, rows) = (self.ctx, self.rows);
        rows.set(Load::Loading);
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            rows.set(
                match post::<_, BranchList>(routes::GIT_BRANCHES, Some(&token), &request_list(repo)).await {
                    Ok(list) => Load::Ready(list),
                    Err(err) => Load::Failed(err.message),
                },
            );
        });
    }

    /// Creates the branch typed in the form, optionally switching to it. The name is checked early; the server
    /// stays authoritative and its refusal shows in the form.
    pub fn create(self) {
        let name = self.name.get_untracked();
        if let Err(message) = vm::valid_new_name(&name) {
            self.form_error.set(Some(message.to_owned()));
            return;
        }
        let Some(repo) = current_repo(self.ctx) else { return };
        let body = request_branch_create(
            repo,
            name,
            non_empty(&self.start.get_untracked()),
            self.switch_to.get_untracked(),
        );
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            match post::<_, GitStatusResponse>(routes::GIT_BRANCH_CREATE, Some(&token), &body).await {
                Ok(answer) => {
                    ctx.state.update(|s| s.git.set_status(answer.status));
                    ctx.error.set(None);
                    self.form_error.set(None);
                    self.name.set(String::new());
                    self.reload();
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_BRANCH_CREATE, &body))) {
                        self.form_error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Checks out `target`. `stash_first` stashes the local changes before the switch. A 409 without
    /// `stash_first` is a dirty tree: the message is kept with the target for the "Stash and switch" button. A
    /// worktree answer is shown as a notice and no switch happens.
    pub fn checkout(self, target: String, stash_first: bool) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let body = request_checkout(repo, target.clone(), stash_first);
            match post::<_, GitCheckoutResponse>(routes::GIT_CHECKOUT, Some(&token), &body).await {
                Ok(answer) => {
                    ctx.state.update(|s| s.git.set_status(answer.status));
                    ctx.error.set(None);
                    self.dirty.set(None);
                    self.checked_out_in.set(answer.worktree_path);
                    self.reload();
                }
                Err(err)
                    if err.status == 409 && !stash_first && !is_trust_error(err.status, &err.message) =>
                {
                    self.dirty.set(Some((target, err.message)));
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_CHECKOUT, &body))) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Opens the delete dialog for `name` and loads its preview (the commits only this branch reaches).
    pub fn open_delete(self, name: String) {
        let Some(repo) = current_repo(self.ctx) else { return };
        self.force.set(false);
        self.needs_force.set(false);
        self.unmerged.set(Vec::new());
        self.deleting.set(Some(name.clone()));
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let body = request_delete(repo, name, false, false);
            match post::<_, GitBranchDeleteResponse>(routes::GIT_BRANCH_DELETE, Some(&token), &body).await {
                Ok(answer) => self.unmerged.set(
                    answer
                        .unmerged_commits
                        .iter()
                        .map(|c| format!("{} {}", c.oid.chars().take(7).collect::<String>(), c.subject))
                        .collect(),
                ),
                Err(err) => {
                    self.deleting.set(None);
                    if !capture_trust(ctx, &err, None) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Deletes the branch of the dialog. A 409 means the branch is not fully merged: the force box appears.
    pub fn confirm_delete(self) {
        let (Some(name), Some(repo)) = (self.deleting.get_untracked(), current_repo(self.ctx)) else {
            return;
        };
        let force = self.force.get_untracked();
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let body = request_delete(repo, name, force, true);
            match post::<_, GitBranchDeleteResponse>(routes::GIT_BRANCH_DELETE, Some(&token), &body).await {
                Ok(answer) if answer.performed => {
                    self.close_delete();
                    ctx.error.set(None);
                    self.reload();
                }
                Ok(_) => ctx.error.set(Some("The branch was not deleted.".to_owned())),
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_BRANCH_DELETE, &body))) {
                        if err.status == 409 {
                            self.needs_force.set(true);
                        }
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Closes the delete dialog and forgets its preview.
    pub fn close_delete(self) {
        self.deleting.set(None);
        self.unmerged.set(Vec::new());
        self.force.set(false);
        self.needs_force.set(false);
    }

    /// Opens the confirmation for merging `name` into the current branch or rebasing onto it.
    pub fn open_op(self, merge: bool, name: String) {
        self.pending_op.set(Some(PendingOp { merge, name }));
    }

    /// Runs the confirmed merge (`git/merge`) or rebase (`git/rebase`). The answer's status is stored either
    /// way, so a conflicted operation leaves the banner (Continue/Abort) over the refreshed tree.
    pub fn confirm_op(self) {
        let (Some(op), Some(repo)) = (self.pending_op.get_untracked(), current_repo(self.ctx)) else {
            return;
        };
        self.pending_op.set(None);
        let ctx = self.ctx;
        spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            let pending = if op.merge {
                pending_op(routes::GIT_MERGE, &request_merge(repo.clone(), op.name.clone()))
            } else {
                pending_op(routes::GIT_REBASE, &request_rebase(repo.clone(), op.name.clone()))
            };
            let result = if op.merge {
                post::<_, GitOperationResponse>(
                    routes::GIT_MERGE,
                    Some(&token),
                    &request_merge(repo, op.name),
                )
                .await
            } else {
                post::<_, GitOperationResponse>(
                    routes::GIT_REBASE,
                    Some(&token),
                    &request_rebase(repo, op.name),
                )
                .await
            };
            match result {
                Ok(answer) => {
                    ctx.state.update(|s| s.git.set_status(answer.status));
                    ctx.error.set(None);
                    if !answer.message.is_empty() {
                        ctx.state.update(|s| s.git.notice = Some(answer.message.clone()));
                    }
                    self.reload();
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending)) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    }

    /// Forgets the pending merge or rebase.
    pub fn close_op(self) {
        self.pending_op.set(None);
    }
}
