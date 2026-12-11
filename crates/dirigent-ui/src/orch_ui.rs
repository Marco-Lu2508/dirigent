//! Browser parts of the orchestration UI (CO11): the halt banner, the ask-user dialogs and the delegation cards.
//! The logic is in `halt_banner.rs`, `ask_state.rs` and `delegation.rs` and is tested natively; this file only
//! compiles for the browser and was not executed. Every server text (question, labels, excerpts) is a text node.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::{ApiError, OrchHaltRequest};
use dirigent_protocol::routes;
use dirigent_types::{QuestionId, QuestionResolution, SessionId};
use gloo_net::http::Request;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use web_sys::RequestCredentials;

use crate::api::{CommandError, post, post_empty};
use crate::app::Ctx;
use crate::ask_state::{AnswerRoute, answer_request, idempotency_key};
use crate::delegation::{DelegationCard, start_request, stop_path};
use crate::halt_banner::{UiRole, banner};
use crate::question::{Drafts, ask_dialog};

static KEYS: AtomicU64 = AtomicU64::new(0);

/// Name of the header that makes an orchestration command repeatable.
const IDEMPOTENCY_HEADER: &str = "Idempotency-Key";

#[allow(clippy::cast_possible_truncation)] // Date::now is whole milliseconds well inside i64.
fn now_ms() -> i64 {
    web_sys::js_sys::Date::now() as i64
}

/// Sends a `POST` with a fresh `Idempotency-Key` and ignores the response body.
async fn post_idem<B: Serialize + ?Sized>(path: &str, csrf: &str, body: &B) -> Result<(), CommandError> {
    let fail = |message: String| CommandError { status: 0, message };
    let key = idempotency_key(now_ms(), KEYS.fetch_add(1, Ordering::Relaxed));
    let request = Request::post(path)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .header(IDEMPOTENCY_HEADER, &key)
        .json(body)
        .map_err(|err| fail(format!("Network error: {err}")))?;
    let response = request.send().await.map_err(|err| fail(format!("Network error: {err}")))?;
    if response.ok() {
        return Ok(());
    }
    let status = response.status();
    let message = match response.json::<ApiError>().await {
        Ok(error) => error.message,
        Err(_) => format!("Request failed with HTTP {status}"),
    };
    Err(CommandError { status, message })
}

/// Sends one answer. A failed send frees the request so it can be answered again; success changes nothing here.
/// The route comes from `ask_state`: a session linked to a task is answered through `TASK_ANSWER` (which
/// itself delivers the answer to the session, moves the task out of `needs_input` and audits it). When the
/// task route refuses the link with 404 — the link was guessed from the working directory and was wrong —
/// the link is dropped and the answer goes through the session route instead, so it is never lost.
fn post_answer(ctx: Ctx, session: &SessionId, request: QuestionId, answer: QuestionResolution) {
    let (path, body, is_task) = ctx.state.with_untracked(|s| {
        let route = s.ask.route_for(session);
        let is_task = matches!(route, AnswerRoute::Task(_));
        let (path, body) = answer_request(&route, session, &request, answer);
        (path, body, is_task)
    });
    let session = session.clone();
    spawn_local(async move {
        let csrf = ctx.csrf.get_untracked();
        match post_idem(&path, &csrf, &body).await {
            Ok(()) => {}
            Err(err) if is_task && err.status == 404 => {
                ctx.state.update(|s| s.ask.unlink_task(&session));
                match post_idem(routes::ANSWER_QUESTION, &csrf, &body).await {
                    Ok(()) => {}
                    Err(err) => {
                        ctx.state.update(|s| s.ask.send_failed(&request));
                        ctx.error.set(Some(err.message));
                    }
                }
            }
            Err(err) => {
                ctx.state.update(|s| s.ask.send_failed(&request));
                ctx.error.set(Some(err.message));
            }
        }
    });
}

/// Answers one request, unless it is already being answered (no double answer). A request the ask state
/// does not know yet (the transcript dialog can answer before the `QuestionAsked` event is folded) is
/// still sent, through the same routing.
pub fn submit(ctx: Ctx, session: &SessionId, request: QuestionId, answer: QuestionResolution) {
    let known = ctx.state.with_untracked(|s| s.ask.has_entry(&request));
    if ctx.state.try_update(|s| s.ask.begin_send(&request)).unwrap_or(false) || !known {
        post_answer(ctx, session, request, answer);
    }
}

/// Dismisses every open request of the session's dialog. The dialog stays until `QuestionResolved` arrives.
pub fn dismiss(ctx: Ctx, session: &SessionId) {
    let sends = ctx.state.try_update(|s| s.ask.dismiss(session)).unwrap_or_default();
    for (request, answer) in sends {
        post_answer(ctx, session, request, answer);
    }
}

/// Everything CO11 shows outside the panels: the halt banner, the question dialogs and the live delegation cards.
#[component]
pub fn OrchOverlay(ctx: Ctx) -> impl IntoView {
    view! {
        <HaltBanner ctx=ctx />
        <AskDialogs ctx=ctx />
        <DelegationStrip ctx=ctx />
    }
}

/// Visible on every page while the halt is engaged. The UI session is always the user, so the release control shows.
#[component]
fn HaltBanner(ctx: Ctx) -> impl IntoView {
    let shown = Memo::new(move |_| ctx.state.with(|s| banner(s.halt, Some(UiRole::User))));
    let release = move |_| {
        spawn_local(async move {
            let csrf = ctx.csrf.get_untracked();
            if let Err(err) = post_idem(routes::ORCH_HALT, &csrf, &OrchHaltRequest { engaged: false }).await {
                ctx.error.set(Some(err.message));
            }
        });
    };
    move || {
        shown.get().map(|view_model| {
            view! {
                <div class="halt-banner" role="alert">
                    <span>{view_model.message}</span>
                    {view_model.can_release.then(|| {
                        view! { <button type="button" class="halt-release" on:click=release>"Release halt"</button> }
                    })}
                </div>
            }
        })
    }
}

/// The dialogs of sessions with an open request. A question the open transcript already renders is not shown twice.
#[component]
fn AskDialogs(ctx: Ctx) -> impl IntoView {
    let drafts: Drafts = RwSignal::new(HashMap::default());
    let dialogs = Memo::new(move |_| {
        ctx.state.with(|s| {
            let mut out = Vec::new();
            for session in s.ask.open_sessions() {
                let Some(mut dialog) = s.ask.dialog_for(&session) else { continue };
                if let Some(view) = s.transcripts.get(&session) {
                    dialog.without_transcript_questions(&view.transcript.items);
                }
                if !dialog.requests.is_empty() {
                    out.push(dialog);
                }
            }
            out
        })
    });
    move || dialogs.get().into_iter().map(|dialog| ask_dialog(dialog, ctx, drafts)).collect_view()
}

/// Cards of the delegations that are still running, each with a stop button, plus the start form of the open
/// session: the open session delegates to a chosen agent with a typed instruction. Start and stop go through the
/// shared `api` helpers (`DELEGATION_START`/`DELEGATION_STOP`); the server's idempotency key is optional there.
#[component]
fn DelegationStrip(ctx: Ctx) -> impl IntoView {
    let cards = Memo::new(move |_| {
        ctx.state.with(|s| s.delegations.live().map(DelegationCard::view).collect::<Vec<_>>())
    });
    let agents = Memo::new(move |_| {
        ctx.state.with(|s| {
            s.agents
                .iter()
                .map(|a| (a.id.as_str().to_owned(), a.name.clone(), a.available))
                .collect::<Vec<_>>()
        })
    });
    let open_session = Memo::new(move |_| ctx.state.with(|s| s.open.clone()));
    let stopping = RwSignal::new(None::<String>);
    let start_agent = RwSignal::new(String::new());
    let start_prompt = RwSignal::new(String::new());
    let starting = RwSignal::new(false);
    let note = RwSignal::new(String::new());

    // Preselect the first available agent (else the first) until the user picks one.
    Effect::new(move |_| {
        if start_agent.get_untracked().is_empty() {
            let choices = agents.get();
            let first = choices
                .iter()
                .find(|(_, _, available)| *available)
                .or_else(|| choices.first())
                .map(|(id, _, _)| id.clone());
            if let Some(id) = first {
                start_agent.set(id);
            }
        }
    });

    let stop = move |id: String| {
        stopping.set(Some(id.clone()));
        note.set(String::new());
        let csrf = ctx.csrf.get_untracked();
        // `DelegationId` is a transparent string; the path builder takes the typed id.
        let path = stop_path(&dirigent_types::DelegationId::new(id));
        spawn_local(async move {
            match post_empty(&path, Some(csrf.as_str()), &serde_json::json!({})).await {
                Ok(()) => note.set("Delegation stopped.".to_owned()),
                Err(err) => note.set(format!("Could not stop the delegation: {}", err.message)),
            }
            stopping.set(None);
        });
    };

    let start = move |_| {
        if starting.get_untracked() {
            return;
        }
        let Some(parent) = ctx.state.with_untracked(|s| s.open.clone()) else {
            note.set("Open a session first; a delegation starts from its parent session.".to_owned());
            return;
        };
        let agent = start_agent.get_untracked();
        if agent.is_empty() {
            note.set("Choose an agent for the child session.".to_owned());
            return;
        }
        let request = match start_request(
            &parent,
            dirigent_types::AgentId::new(agent),
            &start_prompt.get_untracked(),
        ) {
            Ok(request) => request,
            Err(message) => {
                note.set(message.to_owned());
                return;
            }
        };
        starting.set(true);
        note.set(String::new());
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match post::<_, dirigent_types::DelegationId>(
                routes::DELEGATION_START,
                Some(csrf.as_str()),
                &request,
            )
            .await
            {
                Ok(_) => {
                    note.set("Delegation started.".to_owned());
                    start_prompt.set(String::new());
                }
                Err(err) => note.set(format!("Could not start the delegation: {}", err.message)),
            }
            starting.set(false);
        });
    };

    view! {
        <div class="delegation-strip">
            {move || {
                cards
                    .get()
                    .into_iter()
                    .map(|card| {
                        let stop_id = card.id.as_str().to_owned();
                        view! {
                            <section class="delegation-card" aria-label="Delegation">
                                <p class="delegation-status">{card.status}</p>
                                <p class="muted">{format!("{} turns", card.turns)}</p>
                                {card.excerpt.clone().map(|text| view! { <p class="delegation-excerpt">{text}</p> })}
                                <button
                                    type="button"
                                    class="git-button delegation-stop"
                                    disabled=move || stopping.get().is_some()
                                    on:click=move |_| stop(stop_id.clone())
                                >
                                    "Stop delegation"
                                </button>
                            </section>
                        }
                    })
                    .collect_view()
            }}
            <Show when=move || open_session.get().is_some()>
                <section class="delegation-card delegation-start" aria-label="Start a delegation">
                    <label for="delegation-agent">"Child agent"</label>
                    <select
                        id="delegation-agent"
                        on:change=move |ev| start_agent.set(event_target_value(&ev))
                    >
                        {move || {
                            let current = start_agent.get();
                            agents
                                .get()
                                .into_iter()
                                .map(|(id, name, available)| {
                                    let label = if available { name } else { format!("{name} (unavailable)") };
                                    let value = id.clone();
                                    let wanted = current.clone();
                                    let selected_now = move || wanted == value;
                                    view! { <option value=id selected=selected_now>{label}</option> }
                                })
                                .collect_view()
                        }}
                    </select>
                    <label for="delegation-prompt">"Instruction for the child session"</label>
                    <textarea
                        id="delegation-prompt"
                        prop:value=move || start_prompt.get()
                        on:input=move |ev| start_prompt.set(event_target_value(&ev))
                    ></textarea>
                    <button
                        type="button"
                        class="git-button delegation-start-button"
                        disabled=move || starting.get()
                        on:click=start
                    >
                        {move || if starting.get() { "Starting…" } else { "Start delegation" }}
                    </button>
                </section>
            </Show>
            <p role="status" class="delegation-note">{move || note.get()}</p>
        </div>
    }
}

/// The transcript item the server writes into the parent when a delegation ends.
#[must_use]
pub fn summary_item(text: &str) -> impl IntoView {
    view! {
        <section class="delegation-card delegation-summary" aria-label="Delegation finished">
            <p class="delegation-excerpt">{text.to_owned()}</p>
        </section>
    }
}
