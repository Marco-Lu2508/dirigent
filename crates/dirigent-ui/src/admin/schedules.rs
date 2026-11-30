//! Admin page placeholder. Mounted by HM-H8a; shows an empty state only.
#![allow(dead_code)] // Mounted by HM-H8a when an agent is selected.

use leptos::prelude::*;

/// Placeholder admin page.
#[component]
pub fn SchedulesPage() -> impl IntoView {
    view! { <p class="muted empty">"No scheduled jobs."</p> }
}
