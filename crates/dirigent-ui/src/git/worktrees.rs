//! The Worktrees tab and the worktree switcher. Filled by GIT30.

#![allow(dead_code)] // Stub: the callers arrive with GIT30.

use leptos::prelude::*;

use crate::app::Ctx;

/// Worktrees tab. Until GIT30 lands it shows a placeholder.
#[component]
pub fn WorktreesTab(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}

/// Worktree switcher. Until GIT30 lands it shows a placeholder.
#[component]
pub fn WorktreeSwitcher(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
