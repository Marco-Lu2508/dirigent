//! Views of the Worktrees tab: the add form, the rows and the remove confirmation. The state and actions are in `tab`.

use dirigent_types::WorktreeInfo;
use leptos::prelude::*;

use super::tab::TabState;
use super::vm;
use crate::app::Ctx;
use crate::git::confirm::ConfirmDialog;
use crate::git::state::Load;

/// Worktrees tab: the add form, the rows and the remove confirmation.
#[component]
pub fn WorktreesTab(ctx: Ctx) -> impl IntoView {
    let state = TabState::new(ctx);
    Effect::new(move |_| {
        let _ = ctx.state.with(|s| s.git.repo.clone());
        state.reload();
    });
    view! {
        <div class="git-worktrees">
            <AddWorktreeForm state=state />
            <WorktreeRows state=state />
            <RemoveDialog state=state />
        </div>
    }
}

/// The "Add worktree" button and its form.
#[component]
fn AddWorktreeForm(state: TabState) -> impl IntoView {
    view! {
        <button type="button" class="git-button" on:click=move |_| state.adding.set(true)>
            "Add worktree"
        </button>
        <Show when=move || state.adding.get()>
            <form
                class="git-card"
                on:submit=move |ev| {
                    ev.prevent_default();
                    state.submit_add();
                }
            >
                <label>
                    <span>"Branch"</span>
                    <input
                        type="text"
                        prop:value=move || state.name.get()
                        on:input=move |ev| state.name.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    <input
                        type="checkbox"
                        prop:checked=move || state.new_branch.get()
                        on:change=move |ev| state.new_branch.set(event_target_checked(&ev))
                    />
                    <span>"New branch"</span>
                </label>
                <label>
                    <span>"Start point"</span>
                    <input
                        type="text"
                        prop:value=move || state.start.get()
                        on:input=move |ev| state.start.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    <span>"Folder"</span>
                    <input
                        type="text"
                        placeholder=move || vm::slug(&state.name.get())
                        prop:value=move || state.path.get()
                        on:input=move |ev| state.path.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    <input
                        type="checkbox"
                        prop:checked=move || state.open_after.get()
                        on:change=move |ev| state.open_after.set(event_target_checked(&ev))
                    />
                    <span>"Open as new project"</span>
                </label>
                <Show when=move || state.form_error.get().is_some()>
                    <p class="composer-error" role="alert">
                        {move || state.form_error.get().unwrap_or_default()}
                    </p>
                </Show>
                <button type="submit" class="git-button">"Create"</button>
                <button type="button" class="git-button" on:click=move |_| state.adding.set(false)>
                    "Cancel"
                </button>
            </form>
        </Show>
    }
}

/// The rows of the loaded worktrees, or the loading and failure text.
#[component]
fn WorktreeRows(state: TabState) -> impl IntoView {
    move || match state.rows.get() {
        Load::Idle | Load::Loading => view! { <p class="muted">"Loading worktrees"</p> }.into_any(),
        Load::Failed(message) => view! { <p class="composer-error" role="alert">{message}</p> }.into_any(),
        Load::Ready(found) => view! {
            <ul class="git-list">
                {found.into_iter().map(|w| view! { <WorktreeRow state=state w=w /> }).collect_view()}
            </ul>
        }
        .into_any(),
    }
}

/// One worktree: its label, path, dirty marker and the actions the row offers.
// Leptos props are owned values by design, so `w` is taken by value (as in `ConfirmDialog`).
#[allow(clippy::needless_pass_by_value)]
#[component]
fn WorktreeRow(state: TabState, w: WorktreeInfo) -> impl IntoView {
    let actions = vm::row_actions(&w);
    let can_open = actions.contains(&vm::WtAction::Open);
    let can_remove = actions.contains(&vm::WtAction::Remove);
    let label = vm::label(&w);
    let path_text = w.path.clone();
    let dirty_path = w.path.clone();
    let is_dirty = move || state.dirty.get().contains(&dirty_path);
    let (open_w, switch_w, remove_w) = (w.clone(), w.clone(), w.clone());
    view! {
        <li class="git-worktree-row">
            <strong>{label}</strong>
            <span class="muted">{path_text}</span>
            <Show when=is_dirty>
                <span class="git-badge">"changes"</span>
            </Show>
            {can_open
                .then(move || {
                    view! {
                        <button type="button" class="git-button" on:click=move |_| state.open_row(&open_w)>
                            "Open as project"
                        </button>
                    }
                })}
            <button type="button" class="git-button" on:click=move |_| state.switch_row(&switch_w)>
                "Switch"
            </button>
            {can_remove
                .then(move || {
                    view! {
                        <button
                            type="button"
                            class="git-button danger"
                            on:click=move |_| state.ask_remove(remove_w.clone())
                        >
                            "Remove"
                        </button>
                    }
                })}
        </li>
    }
}

/// The remove confirmation: the dirty files of the preview, and "Force remove" when there are any.
#[component]
fn RemoveDialog(state: TabState) -> impl IntoView {
    view! {
        <Show when=move || state.removing.get().is_some()>
            <ConfirmDialog
                title="Remove worktree?".to_owned()
                items=state.remove_files.get()
                confirm_label="Remove".to_owned()
                on_confirm=Callback::new(move |()| state.confirm_remove())
                on_cancel=Callback::new(move |()| state.removing.set(None))
            />
            <Show when=move || !state.remove_files.get().is_empty()>
                <label>
                    <input
                        type="checkbox"
                        prop:checked=move || state.force.get()
                        on:change=move |ev| state.force.set(event_target_checked(&ev))
                    />
                    <span>"Force remove"</span>
                </label>
            </Show>
        </Show>
    }
}
