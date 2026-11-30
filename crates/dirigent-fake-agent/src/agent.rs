//! ACP handlers: initialize, session/new, session/prompt and session/cancel.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::schema::{
    AgentCapabilities, CancelNotification, ContentBlock, InitializeRequest, InitializeResponse,
    LoadSessionRequest, LoadSessionResponse, NewSessionRequest, NewSessionResponse, PromptRequest,
    PromptResponse, SessionId,
};
use agent_client_protocol::{Agent, Stdio};
use tokio::sync::watch;

use crate::runner::Turn;
use crate::scenario::Scenario;

/// Shared state of the fake agent: the scenario, a session counter and the cancel channel of each running turn.
pub struct Shared {
    /// Scenario used for every prompt.
    pub scenario: Scenario,
    /// Counter for generated session ids.
    pub next_session: AtomicU64,
    /// Cancel senders of the turns that are running, keyed by session id.
    pub running: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Set at `initialize` when the client advertises `clientCapabilities.elicitation.form`.
    pub form_supported: AtomicBool,
}

/// Runs the fake agent over stdin and stdout until the client disconnects.
///
/// # Errors
/// Returns an error if the ACP connection fails.
pub async fn serve(scenario: Scenario) -> agent_client_protocol::Result<()> {
    let shared = Arc::new(Shared {
        scenario,
        next_session: AtomicU64::new(1),
        running: Mutex::new(HashMap::new()),
        form_supported: AtomicBool::new(false),
    });
    let init_shared = shared.clone();
    let new_shared = shared.clone();
    let load_shared = shared.clone();
    let prompt_shared = shared.clone();
    let cancel_shared = shared;

    Agent
        .v1()
        .name("dirigent-fake-agent")
        .on_receive_request(
            async move |req: InitializeRequest, responder, _cx| {
                if init_shared.scenario.initialize_delay_ms > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(
                        init_shared.scenario.initialize_delay_ms,
                    ))
                    .await;
                }
                let form =
                    req.client_capabilities.elicitation.as_ref().and_then(|e| e.form.as_ref()).is_some();
                init_shared.form_supported.store(form, Ordering::Relaxed);
                let caps = AgentCapabilities::new().load_session(init_shared.scenario.load_replay.is_some());
                responder.respond(InitializeResponse::new(req.protocol_version).agent_capabilities(caps))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |_req: NewSessionRequest, responder, _cx| {
                let n = new_shared.next_session.fetch_add(1, Ordering::Relaxed);
                responder.respond(NewSessionResponse::new(SessionId::new(format!("sess-{n}"))))
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: LoadSessionRequest, responder, cx| {
                let Some(text) = load_shared.scenario.load_replay.clone() else {
                    return responder.respond_with_error(agent_client_protocol::Error::method_not_found());
                };
                let entry = load_shared.scenario.select(&text).cloned();
                let (_cancel_tx, cancel_rx) = watch::channel(false);
                let chunk_delay = std::time::Duration::from_millis(load_shared.scenario.chunk_delay_ms);
                let task_cx = cx.clone();
                cx.spawn(async move {
                    if let Some(entry) = entry {
                        let mut turn = Turn {
                            cx: task_cx.into(),
                            session_id: req.session_id.clone(),
                            chunk_delay,
                            cancel: cancel_rx,
                            next_message: 0,
                            form_supported: false,
                        };
                        // The replay is the stored conversation: the stop reason has no meaning here.
                        let _ = turn.run_entry(&entry, &text).await;
                    }
                    responder.respond(LoadSessionResponse::new())
                })
            },
            agent_client_protocol::on_receive_request!(),
        )
        .on_receive_request(
            async move |req: PromptRequest, responder, cx| {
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
                let chunk_delay = std::time::Duration::from_millis(prompt_shared.scenario.chunk_delay_ms);
                let registry = prompt_shared.clone();
                let task_cx = cx.clone();
                cx.spawn(async move {
                    let mut turn = Turn {
                        cx: task_cx.into(),
                        session_id: req.session_id.clone(),
                        chunk_delay,
                        cancel: cancel_rx,
                        next_message: 0,
                        form_supported,
                    };
                    let reason = turn.run_entry(&entry, &text).await;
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
