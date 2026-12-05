//! The toolbar of the merge editor: file path, conflict count, navigation, bulk choices, undo and redo, reset, the base
//! toggle and the save button. Save itself is run by the caller.

use leptos::prelude::*;

use super::columns::{update_state, with_state};
use super::state::{MergeState, Side};

/// Toolbar of the merge editor. `on_save` runs when the save button is pressed.
// Leptos props are owned values by design, so `path` is taken by value.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn Toolbar(
    editor: RwSignal<Option<MergeState>>,
    path: String,
    show_base: RwSignal<bool>,
    on_save: Callback<()>,
) -> impl IntoView {
    let counter = move || with_state(editor, |s| s.unresolved().len()).unwrap_or(0);
    let accept = move |side: Side| move |_| update_state(editor, |s| s.accept_all(side));
    view! {
        <div class="merge-toolbar">
            <span class="merge-path">{path}</span>
            <span class="merge-count">{move || format!("{} conflicts left", counter())}</span>
            <button type="button" class="git-button" on:click=move |_| { update_state(editor, |s| { s.prev_conflict(); }); }>
                "Previous conflict"
            </button>
            <button type="button" class="git-button" on:click=move |_| { update_state(editor, |s| { s.next_conflict(); }); }>
                "Next conflict"
            </button>
            <button type="button" class="git-button" on:click=accept(Side::Ours)>"Accept all ours"</button>
            <button type="button" class="git-button" on:click=accept(Side::Theirs)>"Accept all theirs"</button>
            <button type="button" class="git-button" on:click=move |_| { update_state(editor, |s| { s.undo(); }); }>"Undo"</button>
            <button type="button" class="git-button" on:click=move |_| { update_state(editor, |s| { s.redo(); }); }>"Redo"</button>
            <button type="button" class="git-button" on:click=move |_| update_state(editor, MergeState::reset)>"Reset"</button>
            <label class="merge-base-toggle">
                <input
                    type="checkbox"
                    prop:checked=move || show_base.get()
                    on:change=move |ev| show_base.set(event_target_checked(&ev))
                />
                "Show base"
            </label>
            <button
                type="button"
                class="git-button"
                prop:disabled=move || !with_state(editor, MergeState::can_save).unwrap_or(false)
                on:click=move |_| on_save.run(())
            >
                "Save and mark resolved"
            </button>
        </div>
    }
}
