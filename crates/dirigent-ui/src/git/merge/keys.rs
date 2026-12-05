//! Keyboard and scroll sync of the merge editor: which key does what, which chunk the columns reveal, and where the other
//! columns scroll to when one is moved by the user.

use dirigent_types::merge::ChunkChoice;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use super::columns::{update_state, with_state};
use super::panes::vm::{EditorKey, key_action};
use super::scroll::{Anchor, Pane, anchors, sync_offset};
use super::state::MergeState;
use crate::git::diff_vm::ROW_HEIGHT_PX;

/// The scroll positions of the three read-only columns, in pixels.
#[derive(Debug, Clone, Copy)]
pub struct Scrolls {
    /// Scroll of the Ours column.
    pub ours: RwSignal<f64>,
    /// Scroll of the Base column.
    pub base: RwSignal<f64>,
    /// Scroll of the Theirs column.
    pub theirs: RwSignal<f64>,
}

impl Scrolls {
    /// The scroll signal of a read-only pane; `None` for the result pane.
    fn of(self, pane: Pane) -> Option<RwSignal<f64>> {
        match pane {
            Pane::Ours => Some(self.ours),
            Pane::Base => Some(self.base),
            Pane::Theirs => Some(self.theirs),
            Pane::Result => None,
        }
    }
}

/// The anchors of the current state, or none while there is no state.
fn anchor_list(editor: RwSignal<Option<MergeState>>) -> Vec<Anchor> {
    with_state(editor, |s| anchors(s.model(), s.composed(), ROW_HEIGHT_PX)).unwrap_or_default()
}

/// Scrolls the read-only columns so the focused chunk is at the top of each.
pub fn reveal(editor: RwSignal<Option<MergeState>>, scrolls: Scrolls) {
    let focus = with_state(editor, MergeState::focus).flatten();
    let list = anchor_list(editor);
    let Some(anchor) = focus.and_then(|f| list.iter().find(|a| a.chunk == f)) else {
        return;
    };
    scrolls.ours.set(anchor.top[0]);
    scrolls.base.set(anchor.top[1]);
    scrolls.theirs.set(anchor.top[2]);
}

/// A user scroll of pane `from` to `top` moves the other read-only columns to the matching line. The early return
/// when the source already is at `top` stops the echo of a position set here from starting another round.
pub fn sync(editor: RwSignal<Option<MergeState>>, scrolls: Scrolls, from: Pane, top: f64) {
    let Some(cur) = scrolls.of(from) else {
        return;
    };
    if (cur.get_untracked() - top).abs() < 0.5 {
        return;
    }
    cur.set(top);
    let list = anchor_list(editor);
    for pane in [Pane::Ours, Pane::Base, Pane::Theirs] {
        if pane == from {
            continue;
        }
        if let Some(sig) = scrolls.of(pane) {
            sig.set(sync_offset(&list, from, pane, top));
        }
    }
}

/// Chooses `choice` for the focused conflict; does nothing when there is no focus.
fn take_focus(editor: RwSignal<Option<MergeState>>, choice: ChunkChoice) {
    update_state(editor, |s| {
        if let Some(i) = s.focus() {
            let _ = s.choose(i, choice);
        }
    });
}

/// Runs the editor key of a key press on the merge panes. Keys are ignored inside the result textarea, so typing there
/// is never intercepted.
// Leptos event handlers take the event by value.
#[allow(clippy::needless_pass_by_value)]
pub fn on_key(editor: RwSignal<Option<MergeState>>, scrolls: Scrolls, ev: leptos::ev::KeyboardEvent) {
    let in_textarea = ev
        .target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .is_some_and(|el| el.tag_name() == "TEXTAREA");
    if in_textarea {
        return;
    }
    let Some(action) = key_action(&ev.key().to_lowercase(), ev.shift_key()) else {
        return;
    };
    ev.prevent_default();
    match action {
        EditorKey::Next => {
            update_state(editor, |s| {
                s.next_conflict();
            });
            reveal(editor, scrolls);
        }
        EditorKey::Prev => {
            update_state(editor, |s| {
                s.prev_conflict();
            });
            reveal(editor, scrolls);
        }
        EditorKey::TakeOurs => take_focus(editor, ChunkChoice::Ours),
        EditorKey::TakeTheirs => take_focus(editor, ChunkChoice::Theirs),
        EditorKey::Both => take_focus(editor, ChunkChoice::OursThenTheirs),
        EditorKey::Undo => update_state(editor, |s| {
            s.undo();
        }),
        EditorKey::Redo => update_state(editor, |s| {
            s.redo();
        }),
    }
}
