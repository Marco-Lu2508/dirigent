//! The history view. Shows an empty state until HI-H23 lists sessions.

use leptos::prelude::*;

/// History page: an empty state until indexed sessions can be listed.
#[component]
pub fn HistoryPage() -> impl IntoView {
    view! {
        <section class="history" aria-label="History">
            <h2>"History"</h2>
            <p class="muted empty">"No history indexed yet."</p>
        </section>
    }
}
