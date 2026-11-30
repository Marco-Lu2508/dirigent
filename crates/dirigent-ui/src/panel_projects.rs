//! The projects panel: the project list and the run output of the selected project. Filled in by CV-23.

use leptos::prelude::*;

use crate::app::Ctx;
use crate::run_view::RunView;

/// Projects panel. Shows an empty state until projects can be listed; then shows the run output.
#[component]
pub fn ProjectsPanel(ctx: Ctx) -> impl IntoView {
    let empty = move || ctx.state.with(|s| s.projects.is_empty());
    view! {
        <section class="projects" aria-label="Projects">
            <h2>"Projects"</h2>
            <Show when=empty>
                <p class="muted empty">"No projects yet."</p>
            </Show>
            <RunView />
        </section>
    }
}
