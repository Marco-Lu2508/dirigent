//! Views of the Branches tab: the new-branch form, the notices, the local and remote lists and the delete dialog.
//! The state and actions are in `tab.rs`.

use dirigent_types::BranchInfo;
use leptos::prelude::*;

use super::tab::{TabState, start_options};
use super::vm::{self, BranchAction, Section};
use crate::app::Ctx;
use crate::git::confirm::ConfirmDialog;
use crate::git::state::{GitTab, Load};

/// Branches tab: the new-branch form, the notices, the lists and the delete confirmation.
#[component]
pub fn BranchesTab(ctx: Ctx) -> impl IntoView {
    let state = TabState::new(ctx);
    Effect::new(move |_| {
        let _ = ctx.state.with(|s| (s.git.repo.clone(), s.git.seen_revision));
        state.reload();
    });
    view! {
        <div class="git-branches">
            <NewBranchForm state=state />
            <Notices state=state />
            <BranchLists state=state />
            <DeleteDialog state=state />
            <OperationDialog state=state />
        </div>
    }
}

/// Switches the panel to the Worktrees tab.
fn show_worktrees(ctx: Ctx) {
    ctx.state.update(|s| s.git.tab = GitTab::Worktrees);
}

/// The "New branch" form: name, start point, "Switch to it".
#[component]
fn NewBranchForm(state: TabState) -> impl IntoView {
    let name_error = move || {
        let name = state.name.get();
        if name.is_empty() { None } else { vm::valid_new_name(&name).err() }
    };
    view! {
        <form class="git-card" on:submit=move |ev| {
            ev.prevent_default();
            state.create();
        }>
            <label>
                <span>"Name"</span>
                <input
                    type="text"
                    prop:value=move || state.name.get()
                    on:input=move |ev| state.name.set(event_target_value(&ev))
                />
            </label>
            <label>
                <span>"Start point"</span>
                <select
                    prop:value=move || state.start.get()
                    on:change=move |ev| state.start.set(event_target_value(&ev))
                >
                    <option value="">"HEAD"</option>
                    {move || {
                        state
                            .rows
                            .with(start_options)
                            .into_iter()
                            .map(|name| view! { <option value=name.clone()>{name.clone()}</option> })
                            .collect_view()
                    }}
                </select>
            </label>
            <label>
                <input
                    type="checkbox"
                    prop:checked=move || state.switch_to.get()
                    on:change=move |ev| state.switch_to.set(event_target_checked(&ev))
                />
                <span>"Switch to it"</span>
            </label>
            <Show when=move || name_error().is_some()>
                <p class="muted" role="status">{move || name_error().unwrap_or("")}</p>
            </Show>
            <Show when=move || state.form_error.get().is_some()>
                <p role="alert">{move || state.form_error.get().unwrap_or_default()}</p>
            </Show>
            <button type="submit" class="git-button" disabled=move || name_error().is_some() || state.name.get().is_empty()>
                "New branch"
            </button>
        </form>
    }
}

/// The checkout notices: the worktree that holds the branch, and the dirty-tree conflict with its stash button.
#[component]
fn Notices(state: TabState) -> impl IntoView {
    view! {
        <Show when=move || state.checked_out_in.get().is_some()>
            <div class="git-card" role="status">
                <p>{move || format!("Branch is checked out in {}", state.checked_out_in.get().unwrap_or_default())}</p>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| {
                        state.checked_out_in.set(None);
                        show_worktrees(state.ctx);
                    }
                >
                    "Show worktrees"
                </button>
            </div>
        </Show>
        <Show when=move || state.dirty.get().is_some()>
            <div class="git-card" role="alert">
                <p>{move || state.dirty.get().map_or_else(String::new, |(_, message)| message)}</p>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| {
                        if let Some((target, _)) = state.dirty.get_untracked() {
                            state.checkout(target, true);
                        }
                    }
                >
                    "Stash and switch"
                </button>
            </div>
        </Show>
    }
}

/// The local and remote lists, or the loading and failure text.
#[component]
fn BranchLists(state: TabState) -> impl IntoView {
    move || match state.rows.get() {
        Load::Idle | Load::Loading => view! { <p class="muted">"Loading branches…"</p> }.into_any(),
        Load::Failed(message) => view! { <p class="muted" role="alert">{message}</p> }.into_any(),
        Load::Ready(list) => {
            let current = list.current.clone();
            vm::sections(&list)
                .into_iter()
                .map(|section| section_view(state, section, current.as_deref()))
                .collect_view()
                .into_any()
        }
    }
}

/// One titled group of rows.
#[allow(clippy::large_types_passed_by_value)] // TabState is a Copy bundle of signals by design.
fn section_view(state: TabState, section: Section, current: Option<&str>) -> impl IntoView {
    let local = section.title == "Local";
    let heading = section.title;
    let rows =
        section.branches.into_iter().map(|branch| row_view(state, branch, local, current)).collect_view();
    view! {
        <h3>{heading}</h3>
        <ul class="git-list">{rows}</ul>
    }
}

/// One branch row: its name, the upstream and the buttons its actions offer.
#[allow(clippy::large_types_passed_by_value)] // TabState is a Copy bundle of signals by design.
fn row_view(state: TabState, branch: BranchInfo, local: bool, current: Option<&str>) -> impl IntoView {
    let is_current = branch.current || current == Some(branch.name.as_str());
    let actions = if local { vm::row_actions(&branch, is_current) } else { vm::remote_actions() };
    let label = if is_current { format!("{} (current)", branch.name) } else { branch.name.clone() };
    let upstream = branch.upstream.clone();
    let name = branch.name;
    let buttons = actions.into_iter().map(|action| action_button(state, action, name.clone())).collect_view();
    view! {
        <li class="git-branch-row">
            <span class="git-branch-name">{label}</span>
            {upstream.map(|up| view! { <span class="muted">{up}</span> })}
            {buttons}
        </li>
    }
}

/// The button of one row action.
#[allow(clippy::large_types_passed_by_value)] // TabState is a Copy bundle of signals by design.
fn action_button(state: TabState, action: BranchAction, name: String) -> impl IntoView {
    match action {
        BranchAction::Checkout => view! {
            <button type="button" class="git-button" on:click=move |_| state.checkout(name.clone(), false)>
                "Checkout"
            </button>
        }
        .into_any(),
        BranchAction::Merge => view! {
            <button type="button" class="git-button" on:click=move |_| state.open_op(true, name.clone())>
                "Merge"
            </button>
        }
        .into_any(),
        BranchAction::Rebase => view! {
            <button type="button" class="git-button" on:click=move |_| state.open_op(false, name.clone())>
                "Rebase"
            </button>
        }
        .into_any(),
        BranchAction::OpenWorktree => view! {
            <button type="button" class="git-button" on:click=move |_| show_worktrees(state.ctx)>
                "Open worktree"
            </button>
        }
        .into_any(),
        BranchAction::Delete => view! {
            <button type="button" class="git-button danger" on:click=move |_| state.open_delete(name.clone())>
                "Delete"
            </button>
        }
        .into_any(),
    }
}

/// The merge/rebase confirmation: merging uses the route defaults (fast-forward allowed, no squash).
#[component]
fn OperationDialog(state: TabState) -> impl IntoView {
    move || {
        state.pending_op.get().map(|op| {
            let (title, item, confirm) = if op.merge {
                (
                    format!("Merge {} into the current branch?", op.name),
                    "Fast-forward when possible. Conflicts stop with a banner you can continue or abort."
                        .to_owned(),
                    "Merge",
                )
            } else {
                (
                    format!("Rebase the current branch onto {}?", op.name),
                    "History is rewritten. Conflicts stop with a banner you can continue or abort."
                        .to_owned(),
                    "Rebase",
                )
            };
            view! {
                <ConfirmDialog
                    title=title
                    items=vec![item]
                    confirm_label=confirm.to_owned()
                    on_confirm=Callback::new(move |()| state.confirm_op())
                    on_cancel=Callback::new(move |()| state.close_op())
                />
            }
        })
    }
}

/// The delete confirmation: the unique commits of the preview, and the force box after a "not fully merged" refusal.
#[component]
fn DeleteDialog(state: TabState) -> impl IntoView {
    move || {
        state.deleting.get().map(|name| {
            let mut items = state.unmerged.get();
            if items.is_empty() {
                items.push("No commits are unique to this branch.".to_owned());
            }
            view! {
                <ConfirmDialog
                    title=format!("Delete branch {name}")
                    items=items
                    confirm_label="Delete".to_owned()
                    on_confirm=Callback::new(move |()| state.confirm_delete())
                    on_cancel=Callback::new(move |()| state.close_delete())
                />
                <Show when=move || state.needs_force.get()>
                    <label class="git-card">
                        <input
                            type="checkbox"
                            prop:checked=move || state.force.get()
                            on:change=move |ev| state.force.set(event_target_checked(&ev))
                        />
                        <span>"Force delete: the branch is not fully merged"</span>
                    </label>
                </Show>
            }
        })
    }
}
