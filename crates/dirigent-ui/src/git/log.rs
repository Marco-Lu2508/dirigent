//! The Log tab: commit list, author filter and the reset entry. Filled by GIT28.

#![allow(dead_code)] // Stub: the caller arrives with GIT28.

use leptos::prelude::*;

use crate::app::Ctx;

/// Log tab. Until GIT28 lands it shows a placeholder.
#[component]
pub fn LogTab(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
