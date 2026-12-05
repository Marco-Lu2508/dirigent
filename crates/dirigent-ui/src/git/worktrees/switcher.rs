//! The worktree switcher of the composer: a compact select of the open project's worktrees. The rules are in `super::vm`.

use dirigent_protocol::api::{CreateSessionRequest, RepoRef};
use dirigent_types::WorktreeInfo;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{fetch, open_project, open_session, vm};
use crate::actions;
use crate::app::Ctx;
use crate::git::state::Load;

/// Whether the switcher has anything to offer: more than one worktree.
fn offers_switch(list: &Load<Vec<WorktreeInfo>>) -> bool {
    matches!(list, Load::Ready(found) if found.len() > 1)
}

/// Worktree switcher in the composer. Its list loads on focus; the select is hidden unless the repository has more
/// than one worktree. Choosing a worktree opens a new session there and leaves the current one as it is.
#[component]
pub fn WorktreeSwitcher(ctx: Ctx) -> impl IntoView {
    let list = RwSignal::new(Load::<Vec<WorktreeInfo>>::Idle);
    let load = move || {
        let Some((project_id, _)) = open_session(ctx) else { return };
        let repo = RepoRef::Project { project_id, worktree: None };
        list.set(Load::Loading);
        spawn_local(async move {
            list.set(match fetch(ctx, repo).await {
                Ok(found) => Load::Ready(found),
                Err(err) => Load::Failed(err.message),
            });
        });
    };
    let choose = move |path: String| {
        let Some((project_id, agent)) = open_session(ctx) else { return };
        let found = list.with_untracked(|l| match l {
            Load::Ready(found) => found.iter().find(|w| w.path == path).cloned(),
            _ => None,
        });
        let Some(w) = found else { return };
        let plan = vm::switch_plan(&w, Some(&project_id));
        if plan.same_project {
            return;
        }
        let repo = RepoRef::Project { project_id, worktree: None };
        spawn_local(async move {
            let target = if plan.needs_open {
                match open_project(ctx, repo, w.path.clone()).await {
                    Ok(project) => project.id,
                    Err(_) => return,
                }
            } else {
                match w.project_id.clone() {
                    Some(id) => id,
                    None => return,
                }
            };
            let request =
                CreateSessionRequest { project_id: Some(target), ..CreateSessionRequest::new(agent) };
            actions::create_session(ctx, request);
        });
    };
    view! {
        <select
            class="git-worktree-switch"
            aria-label="Switch worktree"
            hidden=move || !offers_switch(&list.get())
            on:focus=move |_| load()
            on:change=move |ev| choose(event_target_value(&ev))
        >
            <option value="">"Worktree"</option>
            {move || match list.get() {
                Load::Ready(found) => found
                    .into_iter()
                    .map(|w| {
                        let label = vm::label(&w);
                        view! { <option value=w.path.clone()>{label}</option> }
                    })
                    .collect_view()
                    .into_any(),
                _ => ().into_any(),
            }}
        </select>
    }
}
