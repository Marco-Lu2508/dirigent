//! The Branches tab: local and remote branches, create, checkout and delete. Filled by GIT29.

#![allow(dead_code)] // Stub: the caller arrives with GIT29.

use leptos::prelude::*;

use crate::app::Ctx;

/// Branches tab. Until GIT29 lands it shows a placeholder.
#[component]
pub fn BranchesTab(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
