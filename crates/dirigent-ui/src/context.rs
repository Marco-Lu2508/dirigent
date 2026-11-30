//! The context-usage meter and the compact button in the composer footer. Drawn by CV-21.

use leptos::prelude::*;

/// Context usage meter. Empty until CV-21 reads the session's usage.
#[component]
pub fn ContextMeter() -> impl IntoView {
    view! { <div class="context-meter"></div> }
}

/// Button that asks the agent to compact its context. Empty until CV-21.
#[component]
pub fn CompactButton() -> impl IntoView {
    view! { <div class="compact-button"></div> }
}
