//! The banner of an operation in progress (merge or rebase). Filled by GIT30.

#![allow(dead_code)] // Stub: the caller arrives with GIT30.

use leptos::prelude::*;

use crate::app::Ctx;

/// Operation banner. Until GIT30 lands it shows a placeholder.
#[component]
pub fn OperationBanner(ctx: Ctx) -> impl IntoView {
    let _ = ctx;
    view! { <p class="muted">"Not available yet"</p> }
}
