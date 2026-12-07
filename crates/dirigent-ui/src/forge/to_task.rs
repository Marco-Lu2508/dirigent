//! Make-a-task action of the forge pane: calls `FORGE_TO_TASK` for one issue or pull request of the selected repository,
//! in the selected project. Disabled until a project is chosen; the server returns the task of the item.

use dirigent_protocol::api::ForgeToTaskResponse;
use dirigent_protocol::routes;
use dirigent_types::{ForgeItemKind, ForgeRef, ProjectId};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::logic::to_task_body;
use super::select::selected_project;
use super::state::REQUEST_FAILED;
use crate::api::post;
use crate::app::Ctx;

/// Builds the item reference of the selected repository for one number.
fn item_of(ctx: Ctx, kind: ForgeItemKind, number: u64) -> Option<ForgeRef> {
    ctx.state.with_untracked(|s| {
        s.forge.repo.as_ref().map(|repo| ForgeRef {
            forge: repo.forge.clone(),
            owner: repo.owner.clone(),
            repo: repo.repo.clone(),
            kind,
            number,
        })
    })
}

/// Sends the make-a-task request for an item and stores the outcome as a notice.
fn send(ctx: Ctx, item: ForgeRef, project: ProjectId) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let body = to_task_body(item, project);
        match post::<_, ForgeToTaskResponse>(routes::FORGE_TO_TASK, Some(csrf.as_str()), &body).await {
            Ok(_) => ctx.state.update(|s| s.forge.notice = Some("Task created from the item.")),
            Err(_) => ctx.state.update(|s| s.forge.notice = Some(REQUEST_FAILED)),
        }
    });
}

/// Makes a task of an issue of the selected repository in the chosen project.
pub fn make_task_from_issue(ctx: Ctx, number: u64) {
    make(ctx, ForgeItemKind::Issue, number);
}

/// Makes a task of a pull request of the selected repository in the chosen project.
pub fn make_task_from_pull(ctx: Ctx, number: u64) {
    make(ctx, ForgeItemKind::Pull, number);
}

/// Shared path of the two buttons. The project is the one the selector shows (see `select::selected_project`). Without a
/// configured project nothing is sent.
fn make(ctx: Ctx, kind: ForgeItemKind, number: u64) {
    let Some(project) = ctx.state.with_untracked(|s| {
        let ids: Vec<ProjectId> = s.projects.iter().map(|p| p.id.clone()).collect();
        selected_project(&ids, s.forge.task_project.as_ref())
    }) else {
        return;
    };
    let Some(item) = item_of(ctx, kind, number) else { return };
    send(ctx, item, project);
}
