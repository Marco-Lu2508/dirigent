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

use crate::api::CommandError;
use crate::app::Ctx;
use crate::ask_state::{answer_request, idempotency_key};
use crate::delegation::DelegationCard;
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
fn post_answer(ctx: Ctx, session: &SessionId, request: QuestionId, answer: QuestionResolution) {
    let (path, body) =
        ctx.state.with_untracked(|s| answer_request(&s.ask.route_for(session), session, &request, answer));
    spawn_local(async move {
        let csrf = ctx.csrf.get_untracked();
        if let Err(err) = post_idem(&path, &csrf, &body).await {
            ctx.state.update(|s| s.ask.send_failed(&request));
            ctx.error.set(Some(err.message));
        }
    });
}

/// Answers one request, unless it is already being answered (no double answer).
pub fn submit(ctx: Ctx, session: &SessionId, request: QuestionId, answer: QuestionResolution) {
    if ctx.state.try_update(|s| s.ask.begin_send(&request)).unwrap_or(false) {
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

/// Cards of the delegations that are still running.
#[component]
fn DelegationStrip(ctx: Ctx) -> impl IntoView {
    let cards = Memo::new(move |_| {
        ctx.state.with(|s| s.delegations.live().map(DelegationCard::view).collect::<Vec<_>>())
    });
    move || {
        cards
            .get()
            .into_iter()
            .map(|card| {
                view! {
                    <section class="delegation-card" aria-label="Delegation">
                        <p class="delegation-status">{card.status}</p>
                        <p class="muted">{format!("{} turns", card.turns)}</p>
                        {card.excerpt.map(|text| view! { <p class="delegation-excerpt">{text}</p> })}
                    </section>
                }
            })
            .collect_view()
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
