//! The three-way merge editor for one conflicted file. Filled by GIT32; its state and scroll logic arrive with GIT31.

#![allow(dead_code)] // Stub: the caller arrives with GIT32.

mod panes;
mod scroll;
mod state;

use leptos::prelude::*;

use crate::app::Ctx;

/// Merge editor. Until GIT32 lands it shows a placeholder.
// Leptos props are owned values by design, so `path` is taken by value.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn MergeEditor(ctx: Ctx, path: String) -> impl IntoView {
    let _ = (ctx, &path);
    view! { <p class="muted">"Not available yet"</p> }
}
