//! Output of a project script run. Drawn by CV-23.

use leptos::prelude::*;

/// Run output pane. Empty until CV-23 draws the selected run.
#[component]
pub fn RunView() -> impl IntoView {
    view! { <pre class="run-output" aria-label="Run output"></pre> }
}
