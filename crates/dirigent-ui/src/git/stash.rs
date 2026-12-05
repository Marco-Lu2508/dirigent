//! The Stash tab: stash list, push, apply, pop, drop and clear. Filled by GIT29.

#![allow(dead_code)] // Stub: the caller arrives with GIT29.

use leptos::prelude::*;

use crate::app::Ctx;

/// Stash tab. Until GIT29 lands it shows a placeholder.
#[component]
pub fn StashTab(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
