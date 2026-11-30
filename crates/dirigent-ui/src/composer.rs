//! Composer: a prompt textarea with Enter to send, and Cancel while the agent is busy.

use dirigent_types::SessionState;
use leptos::ev::SubmitEvent;
use leptos::prelude::*;

use crate::actions::{cancel_turn, submit_prompt};
use crate::app::Ctx;
use crate::attach::{AttachButton, AttachmentTray};
use crate::composer_input::ComposerInput;
use crate::context::{CompactButton, ContextMeter};
use crate::controls::ControlsBar;
use crate::queue_view::QueueView;

/// Prompt input at the bottom of the main pane: queue, attachments, input, and a footer with the controls.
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
    let on_send = Callback::new(move |(): ()| send());
    let attachments = RwSignal::new(Vec::<crate::act_attach::Entry>::new());
    let on_paste = crate::attach::paste_handler(ctx, attachments);

    view! {
        <form class="composer" on:submit=on_submit on:paste=on_paste>
            <QueueView />
            <AttachmentTray ctx=ctx entries=attachments />
            <ComposerInput text=text idle=Signal::derive(idle) on_send=on_send />
            <div class="composer-footer">
                <AttachButton ctx=ctx entries=attachments />
                <ControlsBar />
                <ContextMeter />
                <CompactButton />
                <div class="composer-actions">
                    <Show when=busy>
                        <button type="button" class="btn btn-reject" on:click=move |_| cancel_turn(ctx)>
                            "Cancel"
                        </button>
                    </Show>
                    <button type="submit" disabled=move || !idle()>"Send"</button>
                </div>
            </div>
        </form>
    }
}
