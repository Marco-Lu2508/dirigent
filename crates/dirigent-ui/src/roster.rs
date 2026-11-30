//! The roster: every daemon agent session, below the session list. Shows an empty state until PR-T8 fills it.

use leptos::prelude::*;

use crate::app::Ctx;

/// Roster section. Lists the roster entries the server reported, or an empty state.
#[component]
pub fn Roster(ctx: Ctx) -> impl IntoView {
    let count = move || ctx.state.with(|s| s.catalog.roster_len());
    view! {
        <section class="roster" aria-label="Roster">
            <h2>"Roster"</h2>
            <Show when=move || count() == 0>
                <p class="muted empty">"No sessions in the roster."</p>
            </Show>
        </section>
    }
}
