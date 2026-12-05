//! The diff view: split or inline layout of one file's diff. Filled by GIT26.

#![allow(dead_code)] // Stub: the caller arrives with GIT26.

use dirigent_types::{DiffViewMode, FileDiff};
use leptos::prelude::*;

/// Callbacks of the hunk buttons. Each receives the hunk id of the diff.
#[derive(Debug, Clone, Copy)]
pub struct HunkActions {
    /// Stages one hunk.
    pub stage: Callback<u32>,
    /// Unstages one hunk.
    pub unstage: Callback<u32>,
    /// Discards one hunk.
    pub discard: Callback<u32>,
}

/// Diff of one file. Until GIT26 lands it shows a placeholder.
#[component]
pub fn DiffView(
    file: Signal<FileDiff>,
    mode: Signal<DiffViewMode>,
    actions: Option<HunkActions>,
) -> impl IntoView {
    let _ = (file, mode, actions);
    view! { <p class="muted">"Not available yet"</p> }
}
