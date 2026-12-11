//! The Changes tab component: grouped file list with its keys, the diff pane with hunk actions, the discard dialog.
//! Rules come from `vm`; actions come from the root module `changes`.

use dirigent_protocol::routes;
use dirigent_types::{DiffScope, DiffViewMode, FileDiff, StatusEntry};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::vm::{self, FileAction, GroupKind, Row};
use super::{
    PendingDiscard, PendingHunkDiscard, discard_confirm, discard_hunk_confirmed, discard_preview,
    hunk_action, ignore, select, stage, unstage,
};
use crate::app::Ctx;
use crate::git::commit_box::CommitBox;
use crate::git::confirm::ConfirmDialog;
use crate::git::diff_view::{DiffView, HunkActions};
use crate::git::state::{Load, Selection};

/// Height of the visible list in CSS pixels, used to pick the rows to mount.
const VIEWPORT_PX: f64 = 600.0;

/// The character of a one-character key, `None` for longer key names such as `Enter`.
fn single_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

/// Changes tab: the file list with its keys on the left, the diff of the selected file on the right, and the commit
/// box below the list.
#[component]
pub fn ChangesTab(ctx: Ctx) -> impl IntoView {
    // DiffView reads `Ctx` from context. Providing it here keeps the tab self-contained; the panel level is cleaner
    // once every tab needs it (see the report).
    provide_context(ctx);
    let pending = RwSignal::new(None::<PendingDiscard>);
    let pending_hunk = RwSignal::new(None::<PendingHunkDiscard>);
    let scroll = RwSignal::new(0.0_f64);
    let rows = Memo::new(move |_| ctx.state.with(|s| vm::rows(&s.git.groups())));
    let selected_index = Memo::new(move |_| {
        let sel = ctx.state.with(|s| s.git.selection.clone())?;
        rows.with(|r| vm::index_of(r, &sel))
    });

    // Keys: j and k move the selection; s stages, u unstages and d discards the selected file when its row offers
    // the action. The buttons of the row are the only source of truth for what a key may do.
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        let Some(ch) = single_char(&ev.key()) else { return };
        let rows_now = rows.get_untracked();
        let current = selected_index.get_untracked();
        let selected_row = current.and_then(|i| rows_now.get(i).cloned());
        match ch {
            'j' | 'k' => {
                if let Some(next) = vm::next_selection(&rows_now, current, ch) {
                    select(ctx, next);
                }
            }
            's' | 'u' | 'd' => {
                let Some(Row::File { entry, group }) = selected_row else { return };
                let offers = |action: FileAction| vm::actions(&entry, group).contains(&action);
                let path = entry.path.clone();
                match ch {
                    's' if offers(FileAction::Stage) => stage(ctx, vec![path]),
                    'u' if offers(FileAction::Unstage) => unstage(ctx, vec![path]),
                    'd' if offers(FileAction::Discard) => {
                        discard_preview(ctx, vec![path], group == GroupKind::Untracked, pending);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    };

    let on_scroll = move |ev: leptos::ev::Event| {
        if let Some(el) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) {
            scroll.set(f64::from(el.scroll_top()));
        }
    };

    let list = move || {
        let all = rows.get();
        let total = all.len();
        let range = vm::mounted(total, scroll.get(), VIEWPORT_PX);
        // Row counts stay far below 2^52, so the casts are exact.
        #[allow(clippy::cast_precision_loss)]
        let (top, bottom) =
            (range.start as f64 * vm::ROW_HEIGHT_PX, (total - range.end) as f64 * vm::ROW_HEIGHT_PX);
        let current = selected_index.get();
        let shown: Vec<AnyView> = all[range.clone()]
            .iter()
            .enumerate()
            .map(|(offset, row)| match row {
                Row::Heading { title, count, group } => {
                    heading(ctx, title, *count, *group).into_any()
                }
                Row::File { entry, group } => {
                    let selected = current == Some(range.start + offset);
                    view! { <FileRow ctx=ctx entry=entry.clone() group=*group selected=selected pending=pending /> }
                        .into_any()
                }
            })
            .collect();
        view! {
            <div class="changes-spacer" style=format!("height:{top}px")></div>
            {shown}
            <div class="changes-spacer" style=format!("height:{bottom}px")></div>
        }
    };

    let confirm = move || {
        pending.get().map(|p| {
            let title = if p.include_untracked { "Discard changes and delete untracked files?" } else { "Discard changes?" };
            let items: Vec<String> = p.files.iter().chain(p.untracked.iter()).cloned().collect();
            let on_confirm = Callback::new(move |()| {
                pending.set(None);
                discard_confirm(ctx, p.clone());
            });
            let on_cancel = Callback::new(move |()| pending.set(None));
            view! {
                <ConfirmDialog title=title.to_owned() items=items confirm_label="Discard".to_owned() on_confirm=on_confirm on_cancel=on_cancel />
            }
        })
    };

    // The hunk-discard confirmation (audit 06 F05): the server refuses an unconfirmed discard with 409,
    // so the hunk button only opens this dialog; confirming sends the confirmed request.
    let hunk_confirm = move || {
        pending_hunk.get().map(|p| {
            let items = vec![format!("{} (hunk {})", p.file.path, p.hunk + 1)];
            let on_confirm = Callback::new(move |()| {
                pending_hunk.set(None);
                discard_hunk_confirmed(ctx, p.clone());
            });
            let on_cancel = Callback::new(move |()| pending_hunk.set(None));
            view! {
                <ConfirmDialog title="Discard this hunk?".to_owned() items=items confirm_label="Discard".to_owned() on_confirm=on_confirm on_cancel=on_cancel />
            }
        })
    };

    view! {
        <div class="changes-tab">
            <div class="changes-list" tabindex="0" role="listbox" aria-label="Changed files" on:keydown=on_key on:scroll=on_scroll>
                {list}
            </div>
            <div class="changes-detail">
                <DiffPane ctx=ctx pending_hunk=pending_hunk />
            </div>
            <CommitBox ctx=ctx />
            {confirm}
            {hunk_confirm}
        </div>
    }
}

/// One changed file: status letter, name, the buttons `vm::actions` offers.
#[component]
fn FileRow(
    ctx: Ctx,
    entry: StatusEntry,
    group: GroupKind,
    selected: bool,
    pending: RwSignal<Option<PendingDiscard>>,
) -> impl IntoView {
    let letter = vm::status_letter(&entry, group);
    let name = vm::label(&entry);
    let path = entry.path.clone();
    let selection = Selection { scope: vm::scope_for(group), path: entry.path.clone() };
    let include_untracked = group == GroupKind::Untracked;
    let buttons = vm::actions(&entry, group)
        .iter()
        .copied()
        .map(|action| {
            let path = path.clone();
            let (text, run): (&'static str, Callback<()>) = match action {
                FileAction::Stage => ("Stage", Callback::new(move |()| stage(ctx, vec![path.clone()]))),
                FileAction::Unstage => ("Unstage", Callback::new(move |()| unstage(ctx, vec![path.clone()]))),
                FileAction::Discard => (
                    "Discard",
                    Callback::new(move |()| {
                        discard_preview(ctx, vec![path.clone()], include_untracked, pending);
                    }),
                ),
                FileAction::Open => (
                    "Merge",
                    Callback::new(move |()| ctx.state.update(|s| s.git.merge_path = Some(path.clone()))),
                ),
                FileAction::Ignore => ("Ignore", Callback::new(move |()| ignore(ctx, vec![path.clone()]))),
            };
            view! { <button type="button" class="btn" on:click=move |_| run.run(())>{text}</button> }
                .into_any()
        })
        .collect_view();
    view! {
        <div class="changes-row" class:selected=selected role="option" aria-selected=selected.to_string()>
            <button type="button" class="changes-open" on:click=move |_| select(ctx, selection.clone())>
                <span class="status" aria-label=format!("Status {letter}")>{letter.to_string()}</span>
                <span class="path">{name}</span>
            </button>
            <span class="row-actions">{buttons}</span>
        </div>
    }
}

/// Diff of the selected file with the hunk actions. Shows the state of `GitState.diff`.
#[component]
fn DiffPane(ctx: Ctx, pending_hunk: RwSignal<Option<PendingHunkDiscard>>) -> impl IntoView {
    move || match ctx.state.with(|s| s.git.diff.clone()) {
        Load::Idle => view! { <p class="muted">"Select a file to see its diff."</p> }.into_any(),
        Load::Loading => view! { <p class="muted">"Loading diff…"</p> }.into_any(),
        Load::Failed(message) => view! { <p class="error" role="alert">{message}</p> }.into_any(),
        Load::Ready(file) => diff_with_actions(ctx, file, pending_hunk).into_any(),
    }
}

/// The `DiffView` of a loaded file, wired with the stage, unstage and discard hunk routes. Discarding a
/// hunk opens the confirmation dialog first (the server refuses an unconfirmed discard).
fn diff_with_actions(
    ctx: Ctx,
    file: FileDiff,
    pending_hunk: RwSignal<Option<PendingHunkDiscard>>,
) -> impl IntoView {
    let shown = file.clone();
    let stage_file = file.clone();
    let unstage_file = file.clone();
    let discard_file = file;
    let actions = HunkActions {
        stage: Callback::new(move |hunk: u32| {
            hunk_action(ctx, routes::GIT_STAGE_HUNKS, stage_file.clone(), DiffScope::WorkTree, hunk, false);
        }),
        unstage: Callback::new(move |hunk: u32| {
            hunk_action(ctx, routes::GIT_UNSTAGE_HUNKS, unstage_file.clone(), DiffScope::Staged, hunk, false);
        }),
        discard: Callback::new(move |hunk: u32| {
            pending_hunk.set(Some(PendingHunkDiscard {
                file: discard_file.clone(),
                scope: DiffScope::WorkTree,
                hunk,
            }));
        }),
    };
    view! {
        <DiffView
            file=Signal::derive(move || shown.clone())
            mode=Signal::derive(|| DiffViewMode::Split)
            actions=Some(actions)
        />
    }
}

/// Heading of a group. The select-all checkbox stages the group, or unstages it when the group is staged. The
/// conflict group has no checkbox: its files are resolved one by one in the merge editor.
fn heading(ctx: Ctx, title: &'static str, count: usize, group: GroupKind) -> impl IntoView {
    let checkbox = (group != GroupKind::Conflict).then(|| {
        let all_staged = group == GroupKind::Staged;
        let on_change = move |_| {
            let groups = ctx.state.with_untracked(|s| s.git.groups());
            let paths = vm::group_paths(&groups, group);
            if all_staged {
                unstage(ctx, paths);
            } else {
                stage(ctx, paths);
            }
        };
        view! {
            <input type="checkbox" aria-label=format!("Select all in {title}") prop:checked=all_staged on:change=on_change />
        }
    });
    view! {
        <div class="changes-heading" role="presentation">
            {checkbox}
            <span>{title}</span>
            <span class="muted">{count}</span>
        </div>
    }
}
