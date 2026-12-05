//! The commit box of the Changes tab: message, amend and sign-off, generate and commit. Filled by GIT27.

#![allow(dead_code)] // Stub: the caller arrives with GIT27.

use leptos::prelude::*;

use crate::app::Ctx;

/// Commit box. Until GIT27 lands it shows a placeholder.
#[component]
pub fn CommitBox(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
