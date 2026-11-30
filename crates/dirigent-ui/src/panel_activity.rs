//! The activity panel: sessions that need the user. Rows are drawn by CV-21.

use leptos::prelude::*;

use crate::app::Ctx;
use crate::state::AppState;

/// Activity panel. Says so when nothing needs attention; rows come with CV-21.
#[component]
pub fn ActivityPanel(ctx: Ctx) -> impl IntoView {
    let count = move || ctx.state.with(AppState::attention_count);
    view! {
        <section class="activity" aria-label="Activity">
            <h2>"Activity"</h2>
            <Show when=move || count() == 0>
                <p class="muted empty">"Nothing needs your attention."</p>
            </Show>
        </section>
    }
}
