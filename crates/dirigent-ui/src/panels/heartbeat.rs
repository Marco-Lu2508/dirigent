//! Prime panel placeholder. Mounted by PR-T8 when the capability is present; shows an empty state only.
#![allow(dead_code)] // Mounted by PR-T8 in the session header.

use leptos::prelude::*;

/// Placeholder Prime panel.
#[component]
pub fn HeartbeatPanel() -> impl IntoView {
    view! { <p class="muted empty">"No heartbeat scheduled."</p> }
}
