//! Automation form (P3 CS13a): the name, prompt, agent, cwd, zone and cron fields, and the live next-five preview. The
//! preview URL and the debounce state are pure and tested natively (`tests/schedules_view.rs`). The component only
//! compiles for the browser; its DOM parts were not executed.

use std::fmt::Write;

use dirigent_protocol::api::AutomationPreviewResponse;
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::logic::{FormDraft, FormError, submit_model};
use super::zones::ZONES;
use crate::api::post;
use crate::app::Ctx;

/// How many instants the preview asks for.
pub const PREVIEW_COUNT: u8 = 5;

/// Percent-encodes a query value: unreserved bytes pass, everything else becomes `%XX`.
#[must_use]
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// URL of the preview route for a cron expression and zone. The server checks both values.
#[must_use]
pub fn preview_url(expr: &str, zone: &str) -> String {
    format!(
        "{}?expr={}&zone={}&count={PREVIEW_COUNT}",
        routes::AUTOMATION_PREVIEW,
        encode_query(expr.trim()),
        encode_query(zone)
    )
}

/// The preview state the form shows: nothing typed, a pending request, the instants, or a fixed notice.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PreviewState {
    /// Nothing to preview yet (empty cron field).
    #[default]
    Idle,
    /// A request is due after the debounce; carries the expression it was made for.
    Pending(String),
    /// The server answered with these instants (RFC 3339 UTC).
    Ready(Vec<String>),
    /// The server refused or did not answer; fixed text.
    Failed(&'static str),
}

/// Text of a failed preview.
pub const PREVIEW_FAILED: &str = "The cron expression could not be previewed.";

/// Debounce gate: call on every keystroke. Returns the new state; the caller schedules a timer for `Pending` and
/// only fires the request if the timer's expression still matches the state (no stale answer wins).
#[must_use]
pub fn on_input(expr: &str) -> PreviewState {
    let trimmed = expr.trim();
    if trimmed.is_empty() { PreviewState::Idle } else { PreviewState::Pending(trimmed.to_owned()) }
}

/// Whether a timer for `expr` still applies to the current state.
#[must_use]
pub fn timer_still_current(state: &PreviewState, expr: &str) -> bool {
    matches!(state, PreviewState::Pending(current) if current == expr.trim())
}

/// Folds the answer of a preview request into the state, dropping answers for an expression that is no longer shown.
#[must_use]
pub fn apply_answer(state: &PreviewState, expr: &str, answer: Result<Vec<String>, ()>) -> PreviewState {
    if !timer_still_current(state, expr) {
        return state.clone();
    }
    match answer {
        Ok(instants) => PreviewState::Ready(instants),
        Err(()) => PreviewState::Failed(PREVIEW_FAILED),
    }
}

/// Zone options as `(value, label)` pairs; the label is the value itself.
#[must_use]
pub fn zone_options() -> Vec<(&'static str, &'static str)> {
    ZONES.iter().map(|z| (*z, *z)).collect()
}

/// The form's inline error text for a draft, or `None` when the draft may be sent.
#[must_use]
pub fn inline_error(draft: &FormDraft) -> Option<&'static str> {
    submit_model(draft).err().map(FormError::message)
}

/// Asks the server for the next five instants of an expression.
async fn fetch_preview(expr: String, zone: String) -> Result<Vec<String>, ()> {
    let url = preview_url(&expr, &zone);
    let response = gloo_net::http::Request::get(&url)
        .credentials(web_sys::RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| ())?;
    if !response.ok() {
        return Err(());
    }
    let body = response.json::<AutomationPreviewResponse>().await.map_err(|_| ())?;
    Ok(body.instants)
}

/// Creates or updates an automation. `draft` must already pass [`submit_model`].
pub fn submit(ctx: Ctx, draft: &FormDraft, done: RwSignal<Option<&'static str>>) {
    let Ok(body) = submit_model(draft) else {
        done.set(Some("The automation was not saved."));
        return;
    };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let result =
            post::<_, dirigent_types::Automation>(routes::AUTOMATIONS, Some(csrf.as_str()), &body).await;
        done.set(Some(if result.is_ok() { "Automation saved." } else { "The automation was not saved." }));
    });
}

/// The automation form. Labels are attached to every control; the preview is a live region.
#[component]
pub fn AutomationForm(
    ctx: Ctx,
    draft: RwSignal<FormDraft>,
    preview: RwSignal<PreviewState>,
) -> impl IntoView {
    let notice = RwSignal::new(None::<&'static str>);
    let on_cron = move |ev: leptos::ev::Event| {
        let value = event_target_value(&ev);
        preview.set(on_input(&value));
        draft.update(|d| d.cron.clone_from(&value));
        if let PreviewState::Pending(expr) = preview.get_untracked() {
            let zone = draft.with_untracked(|d| d.zone.clone());
            spawn_local(async move {
                let answer = fetch_preview(expr.clone(), zone).await;
                preview.update(|p| *p = apply_answer(p, &expr, answer));
            });
        }
    };
    view! {
        <form class="automation-form" on:submit=move |ev: leptos::ev::SubmitEvent| {
            ev.prevent_default();
            let current = draft.get_untracked();
            if let Some(text) = inline_error(&current) {
                notice.set(Some(text));
                return;
            }
            submit(ctx, &current, notice);
        }>
            <label for="automation-name">"Name"</label>
            <input id="automation-name" type="text" maxlength="120" required
                prop:value=move || draft.with(|d| d.name.clone())
                on:input=move |ev| draft.update(|d| d.name = event_target_value(&ev)) />
            <label for="automation-prompt">"Prompt"</label>
            <textarea id="automation-prompt"
                prop:value=move || draft.with(|d| d.prompt.clone())
                on:input=move |ev| draft.update(|d| d.prompt = event_target_value(&ev))></textarea>
            <label for="automation-cwd">"Working directory"</label>
            <input id="automation-cwd" type="text"
                prop:value=move || draft.with(|d| d.cwd.clone())
                on:input=move |ev| draft.update(|d| d.cwd = event_target_value(&ev)) />
            <label for="automation-zone">"Time zone"</label>
            <select id="automation-zone"
                on:change=move |ev| draft.update(|d| d.zone = event_target_value(&ev))>
                {zone_options().into_iter().map(|(value, label)| view! {
                    <option value=value selected=move || draft.with(|d| d.zone == value)>{label}</option>
                }).collect_view()}
            </select>
            <label for="automation-cron">"Cron expression"</label>
            <input id="automation-cron" type="text" aria-describedby="automation-preview"
                prop:value=move || draft.with(|d| d.cron.clone())
                on:input=on_cron />
            <p id="automation-preview" aria-live="polite">
                {move || match preview.get() {
                    PreviewState::Idle => String::new(),
                    PreviewState::Pending(_) => "Checking the next runs.".to_owned(),
                    PreviewState::Ready(instants) => instants.join(", "),
                    PreviewState::Failed(text) => text.to_owned(),
                }}
            </p>
            <p role="alert" class="field-error">{move || notice.get().unwrap_or_default()}</p>
            <button type="submit">"Save automation"</button>
        </form>
    }
}
