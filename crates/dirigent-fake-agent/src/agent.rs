//! ACP handlers: initialize, authenticate, session lifecycle, prompt, cancel and the controls methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::schema::{
    AuthenticateRequest, AuthenticateResponse, CancelNotification, ContentBlock, InitializeRequest,
    LoadSessionRequest, LogoutRequest, LogoutResponse, NewSessionRequest, PromptRequest, PromptResponse,
    ResumeSessionRequest, SetSessionConfigOptionRequest, SetSessionModeRequest, SetSessionModeResponse,
};
use agent_client_protocol::v1::{ConnectionTo, Dispatch};
use agent_client_protocol::{Agent, Client, Stdio};
use tokio::sync::watch;

use crate::controls::Session;
use crate::handlers;
use crate::legacy;
use crate::login;
use crate::scenario::Scenario;
use crate::session;

/// Shared state of the fake agent: the scenario, sessions, auth state and running turns.
pub struct Shared {
    /// Scenario used for every prompt.
    pub scenario: Scenario,
    /// Counter for generated session ids.
    pub next_session: AtomicU64,
    /// Cancel senders of the turns that are running, keyed by session id.
    pub running: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Set at `initialize` when the client advertises `clientCapabilities.elicitation.form`.
    pub form_supported: AtomicBool,
    /// Set at `initialize` when the client advertises `clientCapabilities.session.compaction`.
    pub compaction_supported: AtomicBool,
    /// Set at `initialize` when the client advertises `clientCapabilities.auth.terminal`.
    pub terminal_auth_supported: AtomicBool,
    /// Whether the agent method `authenticate` has succeeded.
    pub authenticated: AtomicBool,
    /// Prompt turns finished since the last successful `authenticate`.
    pub turns: AtomicU64,
    /// Live sessions: modes, config values and the start mode label.
    pub sessions: Mutex<HashMap<String, Session>>,
}

/// Runs the fake agent over stdin and stdout until the client disconnects.
///
/// # Errors
/// Returns an error if the ACP connection fails.
#[allow(clippy::too_many_lines)] // one flat list of handler registrations
pub async fn serve(scenario: Scenario) -> agent_client_protocol::Result<()> {
    if scenario.crash_on_start {
        eprintln!("dirigent-fake-agent: crash_on_start");
        std::process::exit(1);
    }
    let shared = Arc::new(Shared {
        scenario,
        next_session: AtomicU64::new(1),
        running: Mutex::new(HashMap::new()),
        form_supported: AtomicBool::new(false),
        compaction_supported: AtomicBool::new(false),
        terminal_auth_supported: AtomicBool::new(false),
        authenticated: AtomicBool::new(false),
        turns: AtomicU64::new(0),
        sessions: Mutex::new(HashMap::new()),
    });
    let init_shared = shared.clone();
    let new_shared = shared.clone();
    let load_shared = shared.clone();
    let legacy_shared = shared.clone();
    let resume_shared = shared.clone();
    let auth_shared = shared.clone();
    let logout_shared = shared.clone();
    let mode_shared = shared.clone();
    let config_shared = shared.clone();
    let prompt_shared = shared.clone();
    let cancel_shared = shared;

    Agent
        .v1()
        .name("dirigent-fake-agent")
        .on_receive_request(
            async move |req: InitializeRequest, responder, _cx| {
                responder.respond(handlers::initialize(&init_shared, &req).await)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: AuthenticateRequest, responder, _cx| match login::authenticate(
                &auth_shared.scenario,
                &req.method_id.to_string(),
            ) {
                Ok(state_file) => {
                    login::mark_authenticated(&auth_shared, state_file);
                    responder.respond(AuthenticateResponse::new())
                }
                Err(error) => responder.respond_with_error(error),
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |_req: LogoutRequest, responder, _cx| match login::logout(&logout_shared) {
                Ok(()) => responder.respond(LogoutResponse::new()),
                Err(error) => responder.respond_with_error(error),
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_dispatch(
            async move |message: Dispatch, cx: ConnectionTo<Client>| {
                legacy::handle(&legacy_shared, message, &cx)
            },
            agent_client_protocol::on_receive_dispatch!(),
        )
        .on_receive_request(
            async move |req: NewSessionRequest, responder, cx| match session::create(
                &new_shared,
                &cx,
                &req.cwd.display().to_string(),
            ) {
                Ok(response) => responder.respond(response),
                Err(error) => responder.respond_with_error(error),
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: ResumeSessionRequest, responder, cx| {
                responder.respond_with_result(handlers::resume(&resume_shared, &cx, &req))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: LoadSessionRequest, responder, cx| {
                let task_cx = cx.clone();
                let shared = load_shared.clone();
                cx.spawn(async move {
                    match session::load(&shared, &task_cx, &req).await {
                        Ok(response) => responder.respond(response),
                        Err(error) => responder.respond_with_error(error),
                    }
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: SetSessionModeRequest, responder, _cx| {
                handlers::set_mode(&mode_shared, &req);
                responder.respond(SetSessionModeResponse::new())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: SetSessionConfigOptionRequest, responder, _cx| {
                responder.respond_with_result(handlers::set_config(&config_shared, &req))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: PromptRequest, responder, cx| {
                if let Err(error) = login::require_auth(&prompt_shared) {
                    return responder.respond_with_error(error);
                }
                let text = prompt_text(&req.prompt);
                let entry = prompt_shared.scenario.select(&text).cloned();
                let Some(entry) = entry else {
                    return responder.respond(PromptResponse::new(
                        agent_client_protocol::v1::schema::StopReason::EndTurn,
                    ));
                };
                let (cancel_tx, cancel_rx) = watch::channel(false);
                if let Ok(mut running) = prompt_shared.running.lock() {
                    running.insert(req.session_id.to_string(), cancel_tx);
                }
                let key = req.session_id.to_string();
                let registry = prompt_shared.clone();
                let (mut turn, state) = handlers::prepare_turn(&prompt_shared, &cx, &req, cancel_rx);
                cx.spawn(async move {
                    let reason = turn.run_entry(&entry, &text).await;
                    if let Some(update) = state {
                        let _ = turn.notify(update);
                    }
                    if let Ok(mut running) = registry.running.lock() {
                        running.remove(&key);
                    }
                    login::finish_turn(&registry);
                    match reason {
                        Ok(reason) => responder.respond(PromptResponse::new(reason)),
                        Err(error) => responder.respond_with_error(error),
                    }
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_notification(
            async move |note: CancelNotification, _cx| {
                if let Ok(running) = cancel_shared.running.lock()
                    && let Some(tx) = running.get(&note.session_id.to_string())
                {
                    let _ = tx.send(true);
                }
                Ok(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .connect_to(Stdio::new())
        .await
}

/// Concatenates the text blocks of a prompt; other block kinds are ignored.
#[must_use]
pub fn prompt_text(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}
