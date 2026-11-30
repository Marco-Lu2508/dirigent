//! Composer: a prompt textarea with Enter to send, and Cancel while the agent is busy.

use dirigent_types::SessionState;
use leptos::ev::{KeyboardEvent, SubmitEvent};
use leptos::prelude::*;

use crate::actions::{cancel_turn, submit_prompt};
use crate::app::Ctx;

/// Prompt input at the bottom of the main pane.
#[component]
pub fn Composer(ctx: Ctx) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let session_state = move || -> Option<SessionState> {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            s.sessions.iter().find(|info| &info.id == id).map(|info| info.state.clone())
        })
    };
    let idle = move || matches!(session_state(), Some(SessionState::Idle));
    let busy = move || session_state().is_some_and(|state| state.is_busy());

    let send = move || {
        if !idle() {
            return;
        }
        let body = text.get_untracked().trim().to_owned();
        if body.is_empty() {
            return;
        }
        text.set(String::new());
        submit_prompt(ctx, body);
    };
    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        send();
    };
    let on_keydown = move |ev: KeyboardEvent| {
        // Enter sends; Shift+Enter inserts a newline.
        if ev.key() == "Enter" && !ev.shift_key() {
            ev.prevent_default();
            send();
        }
    };

    view! {
        <form class="composer" on:submit=on_submit>
            <label for="prompt">"Message"</label>
            <textarea
                id="prompt"
                rows="3"
                prop:value=move || text.get()
                disabled=move || !idle()
                on:input=move |ev| text.set(event_target_value(&ev))
                on:keydown=on_keydown
            ></textarea>
            <div class="composer-actions">
                <Show when=busy>
                    <button type="button" class="btn btn-reject" on:click=move |_| cancel_turn(ctx)>
                        "Cancel"
                    </button>
                </Show>
                <button type="submit" disabled=move || !idle()>"Send"</button>
            </div>
        </form>
    }
}
