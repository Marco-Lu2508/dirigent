//! The three-way merge editor for one conflicted file. `mod.rs` loads the conflict model and shows either the whole-file
//! choices or the editor body; the editor body lives in `view.rs`, the pure logic in `state`, `scroll` and `panes::vm`,
//! and the server calls in `load`.

mod columns;
mod keys;
mod load;
mod panes;
mod scroll;
mod state;
mod toolbar;
mod view;

use dirigent_types::merge::{ConflictModel, ConflictSide};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::app::Ctx;
use crate::git::state::Load;
use state::MergeState;

/// Merge editor. Loads the conflict model of `path` and shows the whole-file choices or the three-pane editor.
// Leptos props are owned values by design, so `path` is taken by value.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn MergeEditor(ctx: Ctx, path: String) -> impl IntoView {
    let model = RwSignal::new(Load::<ConflictModel>::Loading);
    let editor = RwSignal::new(None::<MergeState>);
    let show_base = RwSignal::new(false);
    let reload = {
        let path = path.clone();
        move || {
            let path = path.clone();
            model.set(Load::Loading);
            spawn_local(async move {
                match load::conflict_model(ctx, &path).await {
                    Ok(found) => {
                        editor.set(found.model.clone().map(MergeState::new));
                        model.set(Load::Ready(found));
                    }
                    Err(err) => model.set(Load::Failed(err.message)),
                }
            });
        }
    };
    reload();
    let title = path.clone();
    view! {
        <section class="merge-editor" aria-label=format!("Merge editor: {title}")>
            {move || match model.get() {
                Load::Idle | Load::Loading => view! { <p class="muted">"Loading the conflict"</p> }.into_any(),
                Load::Failed(text) => view! { <p class="git-error" role="alert">{text}</p> }.into_any(),
                Load::Ready(found) => match found.whole_file_only {
                    Some(reason) => whole_file(ctx, path.clone(), format!("{reason:?}"), found.kind).into_any(),
                    None => view! {
                        <view::EditorBody ctx=ctx path=path.clone() model=model editor=editor show_base=show_base reload=reload.clone() />
                    }
                    .into_any(),
                },
            }}
        </section>
    }
}

/// Whole-file resolution: the reason and the buttons that take one side or delete the file.
// Leptos props are owned values by design, so `reason` is taken by value.
#[allow(clippy::needless_pass_by_value)]
fn whole_file(
    ctx: Ctx,
    path: String,
    reason: String,
    kind: dirigent_types::merge::ConflictKind,
) -> impl IntoView {
    use dirigent_types::merge::ConflictKind;
    let deleted_by_us = kind == ConflictKind::DeletedByUs;
    let deleted_by_them = kind == ConflictKind::DeletedByThem;
    // Each handler owns its own copy of the path, so the buttons do not move one another's captures.
    let handler = move |side: ConflictSide, path: String| {
        move |_: leptos::ev::MouseEvent| {
            let path = path.clone();
            spawn_local(async move {
                let _ = load::conflict_side(ctx, &path, side).await;
            });
        }
    };
    let (ours_btn, theirs_btn, delete_btn) = (
        handler(ConflictSide::Ours, path.clone()),
        handler(ConflictSide::Theirs, path.clone()),
        handler(ConflictSide::Delete, path),
    );
    let ours_label = if deleted_by_them { "Keep deleted" } else { "Keep ours" };
    let theirs_label = if deleted_by_us { "Keep deleted" } else { "Keep theirs" };
    view! {
        <div class="git-card">
            <p>{format!("This conflict can only be resolved as a whole file ({reason}).")}</p>
            <div class="merge-whole-actions">
                {(!deleted_by_us).then(|| view! {
                    <button type="button" class="git-button" on:click=ours_btn>{ours_label}</button>
                })}
                {(!deleted_by_them).then(|| view! {
                    <button type="button" class="git-button" on:click=theirs_btn>{theirs_label}</button>
                })}
                <button type="button" class="git-button danger" on:click=delete_btn>
                    "Delete file"
                </button>
            </div>
        </div>
    }
}
