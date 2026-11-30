//! The agents page view. Shows empty states until CAT-17 fills in the list.

use leptos::prelude::*;

use crate::app::Ctx;

/// Agents page: the catalog list, or an empty state when it has no entries.
#[component]
pub fn AgentsPage(ctx: Ctx) -> impl IntoView {
    let summary = move || ctx.state.with(|s| s.catalog.summary());
    view! {
        <section class="agents" aria-label="Agents">
            <h2>"Agents"</h2>
            <Show when=move || summary().entries == 0>
                <p class="muted empty">"No agents in the catalog yet."</p>
            </Show>
            <Show when=move || summary().offline>
                <p class="muted">"The registry is offline; the list shows the last snapshot."</p>
            </Show>
        </section>
    }
}
