//! The Changes tab: grouped changed files and their stage, unstage and discard buttons. Filled by GIT27.

#![allow(dead_code)] // Stub: the caller arrives with GIT27.

use leptos::prelude::*;

use crate::app::Ctx;

/// Changes tab. Until GIT27 lands it shows a placeholder.
#[component]
pub fn ChangesTab(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
