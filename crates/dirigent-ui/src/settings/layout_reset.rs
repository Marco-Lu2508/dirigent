//! The "Reset layout" button of the settings page (TERM17). It calls the same `layout::persist::reset` the palette's
//! `ResetLayout` command calls, so there is one patch path for both.

use leptos::prelude::*;

use crate::app::Ctx;
use crate::layout::persist;

/// The reset button and its status line.
#[component]
pub fn LayoutResetButton(ctx: Ctx) -> impl IntoView {
    let message: RwSignal<String> = RwSignal::new(String::new());
    let on_click = move |_| persist::reset(ctx, message);
    view! {
        <section class="settings-pane layout-reset-pane" aria-labelledby="layout-reset-title">
            <h3 id="layout-reset-title">"Layout"</h3>
            <button type="button" on:click=on_click>"Reset layout"</button>
            <p role="status">{move || message.get()}</p>
        </section>
    }
}
