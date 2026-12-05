//! State and actions of the Worktrees tab. The views are in `tab_view.rs`; the rules are in `super::vm`.

use dirigent_types::WorktreeInfo;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{
    add, current_repo, list, non_empty, open_project, open_session, remove, request_add, select_project, vm,
};
use crate::app::Ctx;
use crate::git::state::Load;

/// Signals and actions of the Worktrees tab. Every field is `Copy`, so the view components pass it by value.
#[derive(Clone, Copy)]
pub struct TabState {
    /// The panel context.
    pub ctx: Ctx,
    /// The loaded worktrees.
    pub rows: RwSignal<Load<Vec<WorktreeInfo>>>,
    /// Paths whose removal preview listed changes; the dirty marker appears only after such a preview.
    pub dirty: RwSignal<Vec<String>>,
    /// The worktree awaiting the removal confirmation.
    pub removing: RwSignal<Option<WorktreeInfo>>,
    /// Dirty files of the removal preview.
    pub remove_files: RwSignal<Vec<String>>,
    /// The "Force remove" box.
    pub force: RwSignal<bool>,
    /// The add form is open.
    pub adding: RwSignal<bool>,
    /// Message of the add form.
    pub form_error: RwSignal<Option<String>>,
    /// Branch name typed in the add form.
    pub name: RwSignal<String>,
    /// The "New branch" box.
    pub new_branch: RwSignal<bool>,
    /// Start point typed in the add form.
    pub start: RwSignal<String>,
    /// Folder typed in the add form.
    pub path: RwSignal<String>,
    /// The "Open as new project" box.
    pub open_after: RwSignal<bool>,
}

impl TabState {
    /// Fresh state with nothing loaded.
    #[must_use]
    pub fn new(ctx: Ctx) -> Self {
        Self {
            ctx,
            rows: RwSignal::new(Load::Idle),
            dirty: RwSignal::new(Vec::new()),
            removing: RwSignal::new(None),
            remove_files: RwSignal::new(Vec::new()),
            force: RwSignal::new(false),
            adding: RwSignal::new(false),
            form_error: RwSignal::new(None),
            name: RwSignal::new(String::new()),
            new_branch: RwSignal::new(false),
            start: RwSignal::new(String::new()),
            path: RwSignal::new(String::new()),
            open_after: RwSignal::new(true),
        }
    }

    /// Loads the worktrees of the selected repository into `rows`.
    pub fn reload(self) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let (ctx, rows) = (self.ctx, self.rows);
        rows.set(Load::Loading);
        spawn_local(async move {
            rows.set(match list(ctx, repo).await {
                Ok(found) => Load::Ready(found),
                Err(err) => Load::Failed(err.message),
            });
        });
    }

    /// Registers `w` as a project and selects it.
    pub fn open_row(self, w: &WorktreeInfo) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let ctx = self.ctx;
        let path = w.path.clone();
        spawn_local(async move {
            if let Ok(project) = open_project(ctx, repo, path).await {
                select_project(ctx, project.id);
            }
        });
    }

    /// Selects the project of `w`; an unregistered tree is registered first.
    pub fn switch_row(self, w: &WorktreeInfo) {
        let current = open_session(self.ctx).map(|(project, _)| project);
        let plan = vm::switch_plan(w, current.as_ref());
        if let (false, Some(id)) = (plan.needs_open, w.project_id.clone()) {
            select_project(self.ctx, id);
            return;
        }
        self.open_row(w);
    }

    /// Asks the server for the removal preview of `w` and opens the confirmation with its dirty files.
    pub fn ask_remove(self, w: WorktreeInfo) {
        let Some(repo) = current_repo(self.ctx) else { return };
        let (ctx, dirty, force, remove_files, removing) =
            (self.ctx, self.dirty, self.force, self.remove_files, self.removing);
        spawn_local(async move {
            if let Ok(preview) = remove(ctx, repo, w.path.clone(), false, false).await {
                let path = w.path.clone();
                let has_changes = !preview.dirty_files.is_empty();
                dirty.update(|d| {
                    d.retain(|p| p != &path);
                    if has_changes {
                        d.push(path);
                    }
                });
                force.set(false);
                remove_files.set(preview.dirty_files);
                removing.set(Some(w));
            }
        });
    }

    /// Removes the worktree awaiting confirmation; the "Force remove" box is sent as `force`.
    pub fn confirm_remove(self) {
        let (Some(repo), Some(w)) = (current_repo(self.ctx), self.removing.get_untracked()) else { return };
        let (ctx, forced, removing, state) = (self.ctx, self.force.get_untracked(), self.removing, self);
        spawn_local(async move {
            if remove(ctx, repo, w.path.clone(), forced, true).await.is_ok() {
                removing.set(None);
                state.reload();
            }
        });
    }

    /// Validates the add form and creates the worktree; "Open as new project" registers and selects it.
    pub fn submit_add(self) {
        let branch = self.name.get_untracked().trim().to_owned();
        let is_new = self.new_branch.get_untracked();
        if let Err(message) = vm::add_valid(&branch, is_new) {
            self.form_error.set(Some(message.to_owned()));
            return;
        }
        let Some(repo) = current_repo(self.ctx) else { return };
        let body = request_add(
            repo.clone(),
            branch,
            is_new,
            non_empty(&self.start.get_untracked()),
            non_empty(&self.path.get_untracked()),
        );
        let open = self.open_after.get_untracked();
        let state = self;
        spawn_local(async move {
            match add(state.ctx, body).await {
                Ok(info) => {
                    state.adding.set(false);
                    state.form_error.set(None);
                    if open && let Ok(project) = open_project(state.ctx, repo, info.path.clone()).await {
                        select_project(state.ctx, project.id);
                    }
                    state.reload();
                }
                Err(err) => state.form_error.set(Some(err.message)),
            }
        });
    }
}
