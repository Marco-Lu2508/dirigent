//! The composer's control bar: model, reasoning, mode and speed pickers. The pickers are CAT-19; this is the empty slot.

use leptos::prelude::*;

/// Toolbar slot in the composer footer. Empty until CAT-19 adds the pickers.
#[component]
pub fn ControlsBar() -> impl IntoView {
    view! { <div class="controls-bar" aria-label="Session controls"></div> }
}
