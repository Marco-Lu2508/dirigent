//! The prompt textarea. Enter sends; Shift+Enter inserts a newline.

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;

/// Prompt textarea. Enter calls `on_send`; the field is disabled while `idle` is false.
#[component]
pub fn ComposerInput(text: RwSignal<String>, idle: Signal<bool>, on_send: Callback<()>) -> impl IntoView {
    let on_keydown = move |ev: KeyboardEvent| {
        if ev.key() == "Enter" && !ev.shift_key() {
            ev.prevent_default();
            on_send.run(());
        }
    };
    view! {
        <label for="prompt">"Message"</label>
        <textarea
            id="prompt"
            rows="3"
            prop:value=move || text.get()
            disabled=move || !idle.get()
            on:input=move |ev| text.set(event_target_value(&ev))
            on:keydown=on_keydown
        ></textarea>
    }
}
