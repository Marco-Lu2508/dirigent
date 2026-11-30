//! The queue of messages waiting behind the running turn. Filled in by CV-19.

use leptos::prelude::*;

/// Queue above the composer. Empty until CV-19 draws the queued messages.
#[component]
pub fn QueueView() -> impl IntoView {
    view! { <div class="queue" aria-label="Queued messages"></div> }
}
