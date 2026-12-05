//! The commit box component: message textarea, amend and sign-off, generate with cancel, and commit. The rules are in
//! `vm`; the requests are the wrappers of `git/api.rs`.

use std::cell::Cell;

use leptos::prelude::*;
use leptos::task::spawn_local;

use super::vm::{build_request, can_commit, subject_hint};
use crate::app::Ctx;
use crate::git::api;

thread_local! {
    /// Counter that makes each generate request id unique within the page session.
    static REQUEST_COUNTER: Cell<u64> = const { Cell::new(0) };
}

/// Current time in milliseconds, for request ids.
#[cfg(target_arch = "wasm32")]
// Date::now is whole milliseconds well inside i64.
#[allow(clippy::cast_possible_truncation)]
fn now_ms() -> i64 {
    web_sys::js_sys::Date::now() as i64
}

/// Native builds have no clock in the browser; the id only has to be unique, which the counter guarantees.
#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> i64 {
    0
}

/// A fresh request id, `format!("{now_ms:x}-{counter}")` as the plan specifies (no uuid dependency).
fn new_request_id() -> String {
    let counter = REQUEST_COUNTER.with(|c| {
        let next = c.get().wrapping_add(1);
        c.set(next);
        next
    });
    format!("{:x}-{counter}", now_ms())
}

/// Commit box below the file list.
#[component]
pub fn CommitBox(ctx: Ctx) -> impl IntoView {
    let message = RwSignal::new(String::new());
    let amend = RwSignal::new(false);
    let signoff = RwSignal::new(false);
    let generating = RwSignal::new(None::<String>);
    let disclosed = RwSignal::new(false);
    let asking = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let staged = Memo::new(move |_| ctx.state.with(|s| s.git.groups().staged.len()));

    let hint = move || subject_hint(&message.get());
    let on_generate = move |_| {
        if generating.get_untracked().is_some() {
            return;
        }
        if !disclosed.get_untracked() {
            // Shown once per page session before the first generate: the staged diff leaves for the agent.
            asking.set(true);
            return;
        }
        start_generate(ctx, message, generating, error);
    };
    let on_confirm_agent = move |_| {
        disclosed.set(true);
        asking.set(false);
        start_generate(ctx, message, generating, error);
    };
    let on_cancel_generate = move |_| {
        let Some(id) = generating.get_untracked() else { return };
        spawn_local(async move {
            let _ = api::commit_message_cancel(ctx, id).await;
        });
    };
    let on_commit = move |_| {
        let Some(repo) = ctx.state.with_untracked(|s| s.git.repo.clone()) else { return };
        let body =
            build_request(repo, &message.get_untracked(), amend.get_untracked(), signoff.get_untracked());
        spawn_local(async move {
            match api::commit(ctx, body).await {
                Ok(_) => {
                    message.set(String::new());
                    error.set(None);
                }
                Err(err) => error.set(Some(err.message)),
            }
        });
    };

    view! {
        <div class="commit-box">
            <label class="commit-label" for="commit-message-input">"Commit message"</label>
            <textarea
                id="commit-message-input"
                aria-label="Commit message"
                rows="4"
                prop:value=move || message.get()
                on:input=move |ev| message.set(event_target_value(&ev))
            ></textarea>
            <p class="muted" class:warn=move || hint().too_long>
                {move || format!("Subject {} / 72 characters", hint().len)}
            </p>
            <div class="commit-options">
                <label>
                    <input type="checkbox" prop:checked=move || amend.get() on:change=move |ev| amend.set(event_target_checked(&ev)) />
                    " Amend"
                </label>
                <label>
                    <input type="checkbox" prop:checked=move || signoff.get() on:change=move |ev| signoff.set(event_target_checked(&ev)) />
                    " Sign off"
                </label>
                <span class="muted">{move || format!("{} staged", staged.get())}</span>
            </div>
            <Show when=move || asking.get()>
                <div class="agent-notice" role="alert">
                    <p>"Sends the staged diff to the commit-message agent."</p>
                    <button type="button" class="btn" on:click=on_confirm_agent>"Continue"</button>
                </div>
            </Show>
            <div class="commit-actions">
                <Show
                    when=move || generating.get().is_some()
                    fallback=move || view! { <button type="button" class="btn" on:click=on_generate>"Generate"</button> }
                >
                    <span class="spinner" aria-live="polite">"Generating…"</span>
                    <button type="button" class="btn" on:click=on_cancel_generate>"Cancel"</button>
                </Show>
                <button
                    type="button"
                    class="btn primary"
                    prop:disabled=move || !can_commit(&message.get(), staged.get(), amend.get())
                    on:click=on_commit
                >
                    "Commit"
                </button>
            </div>
            <Show when=move || error.get().is_some()>
                <pre class="commit-error" role="alert">{move || error.get().unwrap_or_default()}</pre>
            </Show>
        </div>
    }
}

/// Starts a commit-message generation with a fresh request id; the answer fills the textarea.
fn start_generate(
    ctx: Ctx,
    message: RwSignal<String>,
    generating: RwSignal<Option<String>>,
    error: RwSignal<Option<String>>,
) {
    let Some(repo) = ctx.state.with_untracked(|s| s.git.repo.clone()) else { return };
    let id = new_request_id();
    generating.set(Some(id.clone()));
    error.set(None);
    spawn_local(async move {
        let result = api::commit_message(ctx, repo, id).await;
        generating.set(None);
        match result {
            Ok(response) => message.set(response.message),
            Err(err) => error.set(Some(err.message)),
        }
    });
}
