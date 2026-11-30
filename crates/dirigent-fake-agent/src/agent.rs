//! ACP handlers: initialize, authenticate, session lifecycle, prompt, cancel and the controls methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::schema::{
    AgentCapabilities, AuthenticateRequest, AuthenticateResponse, CancelNotification, ContentBlock,
    InitializeRequest, InitializeResponse, LoadSessionRequest, LoadSessionResponse, NewSessionRequest,
    NewSessionResponse, PromptRequest, PromptResponse, ResumeSessionRequest, ResumeSessionResponse, SessionId,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse, SetSessionModeRequest, SetSessionModeResponse,
};
use agent_client_protocol::{Agent, Error, Stdio};
use tokio::sync::watch;

use crate::login::{self, Session};
use crate::runner::Turn;
use crate::scenario::Scenario;

/// JSON-RPC code for "authentication required", used while `auth.required` is unmet.
const AUTH_REQUIRED_CODE: i32 = -32000;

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
    /// Live sessions: modes, config values and the start mode label.
    pub sessions: Mutex<HashMap<String, Session>>,
}

/// Runs the fake agent over stdin and stdout until the client disconnects.
///
/// # Errors
/// Returns an error if the ACP connection fails.
pub async fn serve(scenario: Scenario) -> agent_client_protocol::Result<()> {
    if scenario.crash_on_start {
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
        sessions: Mutex::new(HashMap::new()),
    });
    let init_shared = shared.clone();
    let new_shared = shared.clone();
    let load_shared = shared.clone();
    let resume_shared = shared.clone();
    let auth_shared = shared.clone();
    let mode_shared = shared.clone();
    let config_shared = shared.clone();
    let prompt_shared = shared.clone();
    let cancel_shared = shared;

    Agent
        .v1()
        .name("dirigent-fake-agent")
        .on_receive_request(
            async move |req: InitializeRequest, responder, _cx| {
                let delay = init_shared.scenario.initialize_delay_ms;
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                let caps = &req.client_capabilities;
                init_shared
                    .form_supported
                    .store(caps.elicitation.as_ref().and_then(|e| e.form.as_ref()).is_some(), Ordering::Relaxed);
                init_shared.compaction_supported.store(
                    caps.session.as_ref().and_then(|s| s.compaction.as_ref()).is_some(),
                    Ordering::Relaxed,
                );
                let terminal = caps.auth.terminal;
                init_shared.terminal_auth_supported.store(terminal, Ordering::Relaxed);
                responder.respond(
                    InitializeResponse::new(req.protocol_version)
                        .agent_capabilities(login::agent_capabilities(&init_shared.scenario))
                        .auth_methods(login::auth_methods(&init_shared.scenario, terminal)),
                )
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: AuthenticateRequest, responder, _cx| {
                match login::authenticate(&auth_shared.scenario, &req.method_id.to_string()) {
                    Ok(state_file) => {
                        auth_shared.authenticated.store(true, Ordering::Relaxed);
                        if let Some(path) = state_file {
                            let _ = std::fs::write(path, "authenticated\n");
                        }
                        responder.respond(AuthenticateResponse::new())
                    }
                    Err(error) => responder.respond_with_error(error),
                }
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: NewSessionRequest, responder, cx| {
                if let Err(error) = login::require_auth(&new_shared) {
                    return responder.respond_with_error(error);
                }
                let n = new_shared.next_session.fetch_add(1, Ordering::Relaxed);
                let id = format!("sess-{n}");
                let session = login::new_session(&new_shared.scenario, "new", &req.cwd.display().to_string());
                let response = login::new_session_response(&id, &session, &new_shared.scenario);
                if let Ok(mut sessions) = new_shared.sessions.lock() {
                    sessions.insert(id.clone(), session);
                }
                let _ = login::announce(&cx, &SessionId::new(id), &new_shared.scenario, true);
                responder.respond(response)
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: ResumeSessionRequest, responder, cx| {
                if !resume_shared.scenario.capabilities.resume {
                    return responder.respond_with_error(Error::method_not_found());
                }
                if resume_shared.scenario.fail_resume {
                    return responder.respond_with_error(Error::internal_error().data("resume failed"));
                }
                let id = req.session_id.to_string();
                let session = login::new_session(&resume_shared.scenario, &format!("resume:{id}"), "");
                if let Ok(mut sessions) = resume_shared.sessions.lock() {
                    sessions.insert(id, session);
                }
                let _ = login::announce(&cx, &req.session_id, &resume_shared.scenario, false);
                responder.respond(ResumeSessionResponse::new())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: LoadSessionRequest, responder, cx| {
                if !load_shared.scenario.capabilities.load_session {
                    return responder.respond_with_error(Error::method_not_found());
                }
                let id = req.session_id.to_string();
                let session = login::new_session(&load_shared.scenario, &format!("load:{id}"), "");
                if let Ok(mut sessions) = load_shared.sessions.lock() {
                    sessions.insert(id.clone(), session);
                }
                let sid = req.session_id.clone();
                for entry in &load_shared.scenario.history {
                    if let Err(error) = login::replay_history(&cx, &sid, entry) {
                        return responder.respond_with_error(error);
                    }
                }
                let _ = login::announce(&cx, &req.session_id, &load_shared.scenario, false);
                responder.respond(LoadSessionResponse::new())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: SetSessionModeRequest, responder, _cx| {
                let id = req.session_id.to_string();
                if let Ok(mut sessions) = mode_shared.sessions.lock()
                    && let Some(session) = sessions.get_mut(&id)
                {
                    session.mode = req.mode_id.to_string();
                }
                responder.respond(SetSessionModeResponse::new())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: SetSessionConfigOptionRequest, responder, _cx| {
                let id = req.session_id.to_string();
                let response = match config_shared.sessions.lock() {
                    Ok(mut sessions) => match sessions.get_mut(&id) {
                        Some(session) => {
                            login::apply_config(session, &req);
                            Ok(login::config_response(&config_shared.scenario, session))
                        }
                        None => Err(Error::invalid_params()),
                    },
                    Err(_) => Err(Error::internal_error()),
                };
                match response {
                    Ok(resp) => responder.respond(resp),
                    Err(error) => responder.respond_with_error(error),
                }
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
                let form_supported = prompt_shared.form_supported.load(Ordering::Relaxed);
                let compaction_supported = prompt_shared.compaction_supported.load(Ordering::Relaxed);
                let chunk_delay = std::time::Duration::from_millis(prompt_shared.scenario.chunk_delay_ms);
                let registry = prompt_shared.clone();
                let task_cx = cx.clone();
                let session = prompt_shared.sessions.lock().ok().and_then(|s| s.get(&key).cloned());
                let vars = login::turn_vars(session.as_ref(), &key, &req.prompt);
                let echo = session.as_ref().and_then(|s| login::echo_suffix(&prompt_shared.scenario, s));
                let state = session.as_ref().and_then(|s| login::state_update(&prompt_shared.scenario, s));
                cx.spawn(async move {
                    let mut turn = Turn {
                        cx: task_cx.into(),
                        session_id: req.session_id.clone(),
                        chunk_delay,
                        cancel: cancel_rx,
                        next_message: 0,
                        form_supported,
                        compaction_supported,
                        vars,
                        echo,
                    };
                    let reason = turn.run_entry(&entry, &text).await;
                    if let Some(update) = state {
                        let _ = turn.notify(update);
                    }
                    if let Ok(mut running) = registry.running.lock() {
                        running.remove(&key);
                    }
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
