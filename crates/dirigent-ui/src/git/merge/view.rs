//! The editor body: the toolbar, the stale and manual-edit banners, the three read-only columns, the gutter and the
//! result. Save runs `load::resolve`; the keys and the scroll sync are in `keys.rs`.

use dirigent_types::merge::ConflictModel;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::columns::{Column, Gutter, ResultPane, update_state, with_state};
use super::keys::{Scrolls, on_key, sync};
use super::load;
use super::scroll::Pane;
use super::state::MergeState;
use super::toolbar::Toolbar;
use crate::app::Ctx;
use crate::git::state::Load;

/// Editor body for a conflict with a chunk model. `reload` reloads the model and drops local choices.
// Leptos props are owned values by design, so `path` is taken by value.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn EditorBody(
    ctx: Ctx,
    path: String,
    model: RwSignal<Load<ConflictModel>>,
    editor: RwSignal<Option<MergeState>>,
    show_base: RwSignal<bool>,
    reload: impl Fn() + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let scrolls = Scrolls {
        ours: RwSignal::new(0.0_f64),
        base: RwSignal::new(0.0_f64),
        theirs: RwSignal::new(0.0_f64),
    };
    let stale = RwSignal::new(false);
    let save_path = path.clone();
    let save = Callback::new(move |()| {
        // The token of the model the user resolved against; a 409 means the file changed on disk.
        let token = model.with_untracked(|m| match m {
            Load::Ready(found) => Some(found.token.clone()),
            _ => None,
        });
        let text = with_state(editor, |s| s.result_text().to_owned());
        let (Some(token), Some(text)) = (token, text) else {
            return;
        };
        let path = save_path.clone();
        spawn_local(async move {
            match load::resolve(ctx, &path, &token, &text).await {
                Ok(_) => stale.set(false),
                Err(err) => stale.set(err.status == 409),
            }
        });
    });
    let on_sync = Callback::new(move |(from, top): (Pane, f64)| sync(editor, scrolls, from, top));
    view! {
        <Toolbar editor=editor path=path show_base=show_base on_save=save />
        <Show when=move || stale.get()>
            <div class="git-card" role="alert">
                <p>"The file changed on disk, reload"</p>
                <button type="button" class="git-button" on:click={
                    let reload = reload.clone();
                    move |_| reload()
                }>"Reload"</button>
            </div>
        </Show>
        <Show when=move || with_state(editor, MergeState::is_edited).unwrap_or(false)>
            <div class="git-card" role="status">
                <p>"You edited the result by hand; choices are locked"</p>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| update_state(editor, MergeState::discard_edits)
                >
                    "Discard manual edits"
                </button>
            </div>
        </Show>
        <div class="merge-panes" on:keydown=move |ev| on_key(editor, scrolls, ev)>
            <Column editor=editor pane=Pane::Ours label="Ours" scroll=scrolls.ours on_scroll=on_sync />
            <Show when=move || show_base.get()>
                <Column editor=editor pane=Pane::Base label="Base" scroll=scrolls.base on_scroll=on_sync />
            </Show>
            <Column editor=editor pane=Pane::Theirs label="Theirs" scroll=scrolls.theirs on_scroll=on_sync />
            <Gutter editor=editor show_base=show_base />
            <div class="merge-result-col">
                <h3>"Result"</h3>
                <ResultPane editor=editor />
            </div>
        </div>
    }
}
