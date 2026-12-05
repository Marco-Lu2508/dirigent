//! Views of the Stash tab: the list with its row buttons, the push dialog, the conflict notice, the confirmation and
//! the stash diff. The state and actions are in `tab.rs`.

use dirigent_types::{DiffFileEntry, DiffViewMode, FileDiff};
use leptos::prelude::*;

use super::tab::{Pending, TabState};
use super::vm;
use crate::app::Ctx;
use crate::git::confirm::ConfirmDialog;
use crate::git::diff_view::DiffView;
use crate::git::state::Load;

/// Stash tab: the notices, the push button, the list, the stash diff and the confirmation.
#[component]
pub fn StashTab(ctx: Ctx) -> impl IntoView {
    // `DiffView` reads `Ctx` from context; provide it here so the stash diff gets the word-diff setting.
    provide_context(ctx);
    let state = TabState::new(ctx);
    Effect::new(move |_| {
        let _ = ctx.state.with(|s| (s.git.repo.clone(), s.git.seen_revision));
        state.reload();
    });
    view! {
        <div class="git-stash">
            <div class="git-stash-bar">
                <button type="button" class="git-button" on:click=move |_| state.pushing.set(true)>
                    "Stash changes"
                </button>
                <button type="button" class="git-button danger" on:click=move |_| state.open_confirm(Pending::Clear)>
                    "Clear stash"
                </button>
            </div>
            <Show when=move || state.pushing.get()>
                <PushDialog state=state />
            </Show>
            <Show when=move || state.conflicts.get().is_some()>
                <div class="git-card" role="alert">
                    <p>{move || state.conflicts.get().unwrap_or_default()}</p>
                </div>
            </Show>
            <StashRows state=state />
            <StashDiff state=state />
            <Confirm state=state />
        </div>
    }
}

/// The "Stash changes" dialog: message, include untracked, keep index.
#[component]
fn PushDialog(state: TabState) -> impl IntoView {
    view! {
        <form class="git-card" role="dialog" aria-label="Stash changes" on:submit=move |ev| {
            ev.prevent_default();
            state.push();
        }>
            <label>
                <span>"Message"</span>
                <input
                    type="text"
                    prop:value=move || state.message.get()
                    on:input=move |ev| state.message.set(event_target_value(&ev))
                />
            </label>
            <label>
                <input
                    type="checkbox"
                    prop:checked=move || state.include_untracked.get()
                    on:change=move |ev| state.include_untracked.set(event_target_checked(&ev))
                />
                <span>"Include untracked files"</span>
            </label>
            <label>
                <input
                    type="checkbox"
                    prop:checked=move || state.keep_index.get()
                    on:change=move |ev| state.keep_index.set(event_target_checked(&ev))
                />
                <span>"Keep index"</span>
            </label>
            <Show when=move || state.form_error.get().is_some()>
                <p role="alert">{move || state.form_error.get().unwrap_or_default()}</p>
            </Show>
            <div class="dialog-actions">
                <button type="button" class="git-button" on:click=move |_| state.pushing.set(false)>"Cancel"</button>
                <button type="submit" class="git-button">"Stash"</button>
            </div>
        </form>
    }
}

/// The stash list, or the loading and failure text. Each row shows its title and the apply, pop and drop buttons.
#[component]
fn StashRows(state: TabState) -> impl IntoView {
    move || match state.rows.get() {
        Load::Idle | Load::Loading => view! { <p class="muted">"Loading stashes…"</p> }.into_any(),
        Load::Failed(message) => view! { <p class="muted" role="alert">{message}</p> }.into_any(),
        Load::Ready(list) if list.entries.is_empty() => {
            view! { <p class="muted">"No stashes."</p> }.into_any()
        }
        Load::Ready(list) => {
            let rows = list
                .entries
                .into_iter()
                .map(|entry| {
                    let index = entry.index;
                    let title = vm::title(&entry);
                    let meta = format!("on {}", entry.branch);
                    view! {
                        <li class="git-stash-row">
                            <button type="button" class="git-link" on:click=move |_| state.show_stash(index)>
                                {title}
                            </button>
                            <span class="muted">{meta}</span>
                            <button type="button" class="git-button" on:click=move |_| state.apply(index, false)>"Apply"</button>
                            <button type="button" class="git-button" on:click=move |_| state.apply(index, true)>"Pop"</button>
                            <button type="button" class="git-button danger" on:click=move |_| state.open_confirm(Pending::Drop(index))>
                                "Drop"
                            </button>
                        </li>
                    }
                })
                .collect_view();
            view! { <ul class="git-list">{rows}</ul> }.into_any()
        }
    }
}

/// The changed files of the selected stash, and the diff of the file chosen from them.
#[component]
fn StashDiff(state: TabState) -> impl IntoView {
    let files = move || match state.files.get() {
        Load::Idle => None,
        Load::Loading => Some(view! { <p class="muted">"Loading files…"</p> }.into_any()),
        Load::Failed(message) => Some(view! { <p class="muted" role="alert">{message}</p> }.into_any()),
        Load::Ready(found) => {
            let items = found
                .files
                .into_iter()
                .map(|entry: DiffFileEntry| {
                    let label = entry.path.clone();
                    view! {
                        <li>
                            <button type="button" class="git-link" on:click=move |_| state.open_file(entry.clone())>
                                {label}
                            </button>
                        </li>
                    }
                })
                .collect_view();
            Some(view! { <ul class="git-list">{items}</ul> }.into_any())
        }
    };
    let file_view = move || match state.file.get() {
        Load::Ready(diff) => Some(diff_panel(diff)),
        Load::Loading => Some(view! { <p class="muted">"Loading diff…"</p> }.into_any()),
        Load::Failed(message) => Some(view! { <p class="muted" role="alert">{message}</p> }.into_any()),
        Load::Idle => None,
    };
    view! {
        <div class="git-stash-diff">{files}</div>
        <div class="git-stash-file">{file_view}</div>
    }
}

/// The diff of one file of the stash, in the shared diff view without hunk buttons.
fn diff_panel(diff: FileDiff) -> leptos::prelude::AnyView {
    let file = Signal::derive(move || diff.clone());
    let mode = Signal::derive(|| DiffViewMode::Split);
    view! { <DiffView file=file mode=mode actions=None /> }.into_any()
}

/// The shared confirmation of drop and clear, with the preview of the server.
#[component]
fn Confirm(state: TabState) -> impl IntoView {
    move || {
        state.pending.get().map(|pending| {
            let (title, label) = match pending {
                Pending::Drop(index) => (format!("Drop stash@{{{index}}}"), "Drop"),
                Pending::Clear => ("Clear all stashes".to_owned(), "Clear"),
            };
            view! {
                <ConfirmDialog
                    title=title
                    items=state.preview.get()
                    confirm_label=label.to_owned()
                    on_confirm=Callback::new(move |()| state.confirm())
                    on_cancel=Callback::new(move |()| state.close_confirm())
                />
            }
        })
    }
}
