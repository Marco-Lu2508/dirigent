//! The dictation button of the composer (P5 PFM4). It is rendered only when `GET /api/v1/voice/status` reports an
//! available provider. A press starts a recording, a second press stops it and uploads it. The transcript goes in at
//! the caret with the browser's `insertText` command, so the composer keeps its undo history.
//! Not executed on this host (no browser): this file is checked by the wasm32 clippy run only.

use dirigent_protocol::api::VoiceStatus;
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlDocument, HtmlTextAreaElement};

use super::logic::{RecEvent, RecState, button_visible, insert_at, step};
use super::recorder;
use crate::app::Ctx;
use crate::i18n::tr;

/// The id of the composer's prompt textarea (see `composer_input.rs`).
const PROMPT_ID: &str = "prompt";

/// Fetches `GET /api/v1/voice/status`. Any failure counts as no status, so the button stays hidden.
async fn fetch_status() -> Option<VoiceStatus> {
    let response = gloo_net::http::Request::get(routes::VOICE_STATUS).send().await.ok()?;
    response.json::<VoiceStatus>().await.ok()
}

/// Inserts `text` at the caret of the prompt textarea as plain text (never as markup). The browser's `insertText`
/// command is tried first, because it joins the undo history. When the command is refused, the value is set by hand
/// at the caret and an `input` event is sent so the composer's signal follows.
pub fn insert_transcript(text: &str) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else { return };
    let Some(area) = document
        .get_element_by_id(PROMPT_ID)
        .and_then(|element| element.dyn_into::<HtmlTextAreaElement>().ok())
    else {
        return;
    };
    let _ = area.focus();
    let by_command = document.dyn_ref::<HtmlDocument>().is_some_and(|html| {
        html.exec_command_with_show_ui_and_value("insertText", false, text).unwrap_or(false)
    });
    if by_command {
        return;
    }
    let value = area.value();
    let units = u32::try_from(value.encode_utf16().count()).unwrap_or(u32::MAX);
    let caret = area.selection_start().ok().flatten().unwrap_or(units) as usize;
    let (next, caret_after) = insert_at(&value, caret, text);
    area.set_value(&next);
    let position = u32::try_from(caret_after).unwrap_or(u32::MAX);
    let _ = area.set_selection_range(position, position);
    if let Ok(event) = Event::new("input") {
        let _ = area.dispatch_event(&event);
    }
}

/// The dictation button. It is not rendered at all when no provider is available.
#[component]
pub fn DictationButton(ctx: Ctx) -> impl IntoView {
    let status = RwSignal::new(None::<VoiceStatus>);
    let state = RwSignal::new(RecState::Idle);
    spawn_local(async move {
        status.set(fetch_status().await);
    });

    let on_click = move |_| {
        let mut current = state.get_untracked();
        // A finished or failed attempt is dismissed by the next press.
        if matches!(current, RecState::Done | RecState::Failed(_))
            && let Some(next) = step(current, RecEvent::Reset)
        {
            state.set(next);
            current = next;
        }
        match current {
            RecState::Idle => {
                if let Some(next) = step(current, RecEvent::Press) {
                    state.set(next);
                    recorder::start(state, ctx.csrf.get_untracked());
                }
            }
            RecState::Recording => {
                if let Some(next) = step(current, RecEvent::Press) {
                    state.set(next);
                    recorder::stop(state);
                }
            }
            RecState::Uploading | RecState::Done | RecState::Failed(_) => {}
        }
    };

    let label = move || match state.get() {
        RecState::Recording => tr("voice.stop"),
        _ => tr("voice.start"),
    };
    let message = move || match state.get() {
        RecState::Failed(reason) => Some(tr(reason.message_key())),
        _ => None,
    };

    view! {
        <Show when=move || button_visible(status.get().as_ref())>
            <button
                type="button"
                class="btn dictation"
                aria-pressed=move || matches!(state.get(), RecState::Recording).to_string()
                disabled=move || matches!(state.get(), RecState::Uploading)
                on:click=on_click
            >
                {label}
            </button>
            <Show when=move || message().is_some()>
                <span class="composer-error" role="alert">{move || message().unwrap_or_default()}</span>
            </Show>
        </Show>
    }
}
