//! Commands the UI sends to the server, as fire-and-forget async helpers that report failures to the error banner.

use dirigent_protocol::api::{
    Ack, BootstrapResponse, CreateSessionRequest, PermissionAnswerRequest, SessionRef, TranscriptResponse,
};
use dirigent_protocol::routes;
use dirigent_types::{PermissionRequestId, SessionId, SessionInfo};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::json;

use crate::api::{CommandError, post};
use crate::app::{Ctx, Gate};

/// The CSRF token from the last bootstrap; empty before it.
fn csrf(ctx: Ctx) -> String {
    ctx.csrf.get_untracked()
}

fn report(ctx: Ctx, err: &CommandError) {
    ctx.error.set(Some(err.message.clone()));
}

/// The open session, if any.
fn open_session(ctx: Ctx) -> Option<SessionId> {
    ctx.state.with_untracked(|s| s.open.clone())
}

/// Loads bootstrap state. Moves the gate to ready, to pairing on 401, or — while the first bootstrap is
/// still running — to the failed gate with a retry instead of spinning on "Connecting…" forever (F03). A
/// failed reload while the workspace is up only reports to the banner.
///
/// # Errors
///
/// Returns the command error so the caller can decide whether to connect the event stream.
pub async fn bootstrap(ctx: Ctx) -> Result<(), CommandError> {
    match post::<_, BootstrapResponse>(routes::BOOTSTRAP, None, &json!({})).await {
        Ok(boot) => {
            ctx.csrf.set(boot.csrf_token.clone());
            ctx.state.update(|s| s.load_bootstrap(&boot));
            ctx.boot_error.set(None);
            ctx.gate.set(Gate::Ready);
            Ok(())
        }
        Err(err) => {
            let loading = ctx.gate.get_untracked() == Gate::Loading;
            match crate::bootstrap_logic::boot_action(loading, err.status) {
                crate::bootstrap_logic::BootAction::Pairing => ctx.gate.set(Gate::Pairing),
                crate::bootstrap_logic::BootAction::Failed => {
                    ctx.boot_error.set(Some(err.message.clone()));
                    ctx.gate.set(Gate::Failed);
                }
                crate::bootstrap_logic::BootAction::BannerOnly => report(ctx, &err),
            }
            Err(err)
        }
    }
}

/// Reloads bootstrap state and the open transcript after a gap or a server resync. While one reload is in
/// flight, further resync requests are dropped instead of spawning a storm of parallel reloads (F04); the
/// next gapped event after it finishes starts a fresh one.
pub async fn reload(ctx: Ctx) {
    let mut in_flight = ctx.resync_in_flight.get_untracked();
    if !crate::bootstrap_logic::begin_resync(&mut in_flight) {
        return;
    }
    ctx.resync_in_flight.set(true);
    reload_inner(ctx).await;
    ctx.resync_in_flight.set(false);
}

async fn reload_inner(ctx: Ctx) {
    if bootstrap(ctx).await.is_err() {
        return;
    }
    if let Some(id) = open_session(ctx) {
        load_transcript(ctx, id).await;
    }
}

/// Fetches the full transcript of one session and stores it.
pub async fn load_transcript(ctx: Ctx, session_id: SessionId) {
    let token = csrf(ctx);
    let body = SessionRef { session_id };
    match post::<_, TranscriptResponse>(routes::GET_TRANSCRIPT, Some(token.as_str()), &body).await {
        Ok(response) => ctx.state.update(|s| s.load_transcript(&response)),
        Err(err) => report(ctx, &err),
    }
}

/// Creates a session from a prepared request, opens it and loads its (empty) transcript.
pub fn create_session(ctx: Ctx, request: CreateSessionRequest) {
    spawn_local(async move {
        let token = csrf(ctx);
        match post::<_, SessionInfo>(routes::CREATE_SESSION, Some(token.as_str()), &request).await {
            Ok(info) => {
                let id = info.id.clone();
                ctx.state.update(|s| {
                    s.sessions.retain(|known| known.id != info.id);
                    s.sessions.insert(0, info);
                    s.open = Some(id.clone());
                });
                load_transcript(ctx, id).await;
            }
            Err(err) => report(ctx, &err),
        }
    });
}

/// Opens a session in the main pane and loads its transcript.
pub fn open(ctx: Ctx, session_id: SessionId) {
    ctx.state.update(|s| s.open = Some(session_id.clone()));
    spawn_local(load_transcript(ctx, session_id));
}

/// Cancels the running turn of the open session.
pub fn cancel_turn(ctx: Ctx) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    spawn_local(async move {
        let token = csrf(ctx);
        let body = SessionRef { session_id };
        if let Err(err) = post::<_, Ack>(routes::CANCEL, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}

/// Answers a permission request of the open session. `option_id` of `None` cancels it.
pub fn answer_permission(ctx: Ctx, request_id: PermissionRequestId, option_id: Option<String>) {
    let Some(session_id) = open_session(ctx) else {
        return;
    };
    spawn_local(async move {
        let token = csrf(ctx);
        let body = PermissionAnswerRequest { session_id, request_id, option_id };
        if let Err(err) = post::<_, Ack>(routes::ANSWER_PERMISSION, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}
