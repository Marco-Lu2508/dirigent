//! The Dirigent browser UI. Implemented in task P0-T6; this is the empty shell.

use leptos::prelude::*;

/// Root component.
#[component]
fn App() -> impl IntoView {
    view! { <main class="app"><h1>"Dirigent"</h1></main> }
}

fn main() {
    leptos::mount::mount_to_body(App);
}
