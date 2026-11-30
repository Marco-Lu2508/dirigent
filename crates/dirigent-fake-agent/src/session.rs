//! Session lifecycle helpers: creating, loading and announcing sessions.

use std::sync::atomic::Ordering;
use std::time::Duration;

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AvailableCommand, AvailableCommandInput, AvailableCommandsUpdate, ContentBlock, ContentChunk,
    LoadSessionRequest, LoadSessionResponse, NewSessionResponse, SessionId, SessionInfoUpdate,
    SessionNotification, SessionUpdate, TextContent, UnstructuredCommandInput,
};
use agent_client_protocol::{Client, Error};
use tokio::sync::watch;

use crate::agent::Shared;
use crate::controls;
use crate::runner::Turn;
use crate::scenario::{CommandSpec, HistoryEntry, HistoryRole, Scenario};
use crate::steps::Vars;

/// Creates a session for `session/new`: stores its state, announces title and commands, returns the response.
///
/// # Errors
/// Returns an error when authentication is required and missing, or the connection to the client fails.
pub fn create(shared: &Shared, cx: &ConnectionTo<Client>, cwd: &str) -> Result<NewSessionResponse, Error> {
    crate::login::require_auth(shared)?;
    let n = shared.next_session.fetch_add(1, Ordering::Relaxed);
    let id = format!("sess-{n}");
    let session = controls::new_session(&shared.scenario, "new", cwd);
    let response = controls::new_session_response(&id, &session, &shared.scenario);
    if let Ok(mut sessions) = shared.sessions.lock() {
        sessions.insert(id.clone(), session);
    }
    announce(cx, &SessionId::new(id), &shared.scenario, true)?;
    Ok(response)
}

/// Handles `session/load`: replays `history` and the `load_replay` entry (before the response), then announces.
///
/// # Errors
/// Returns `method_not_found` when neither `capabilities.load_session` nor `load_replay` is set.
pub async fn load(
    shared: &Shared,
    cx: &ConnectionTo<Client>,
    req: &LoadSessionRequest,
) -> Result<LoadSessionResponse, Error> {
    let scenario = &shared.scenario;
    if !scenario.capabilities.load_session && scenario.load_replay.is_none() {
        return Err(Error::method_not_found());
    }
    let id = req.session_id.to_string();
    if let Ok(mut sessions) = shared.sessions.lock() {
        sessions.insert(id.clone(), controls::new_session(scenario, &format!("load:{id}"), ""));
    }
    for entry in &scenario.history {
        replay_history(cx, &req.session_id, entry)?;
    }
    if let Some(text) = &scenario.load_replay
        && let Some(entry) = scenario.select(text)
    {
        let (_cancel_tx, cancel) = watch::channel(false);
        let mut turn = Turn {
            cx: cx.clone().into(),
            session_id: req.session_id.clone(),
            chunk_delay: Duration::from_millis(scenario.chunk_delay_ms),
            cancel,
            next_message: 0,
            form_supported: false,
            compaction_supported: false,
            vars: Vars::default(),
            echo: None,
        };
        // The replay is the stored conversation: the stop reason has no meaning here.
        let _ = turn.run_entry(entry, text).await;
    }
    announce(cx, &req.session_id, scenario, false)?;
    Ok(LoadSessionResponse::new())
}

/// Sends the title and command list a session announces after it starts.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub fn announce(
    cx: &ConnectionTo<Client>,
    session_id: &SessionId,
    scenario: &Scenario,
    with_title: bool,
) -> Result<(), Error> {
    if with_title && let Some(title) = &scenario.title {
        let update = SessionUpdate::SessionInfoUpdate(SessionInfoUpdate::new().title(title.clone()));
        cx.send_notification(SessionNotification::new(session_id.clone(), update))?;
    }
    if !scenario.commands.is_empty() {
        let list = scenario.commands.iter().map(command).collect();
        let update = SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(list));
        cx.send_notification(SessionNotification::new(session_id.clone(), update))?;
    }
    Ok(())
}

fn command(spec: &CommandSpec) -> AvailableCommand {
    let mut out = AvailableCommand::new(spec.name.clone(), spec.description.clone());
    if let Some(hint) = &spec.input_hint {
        out = out.input(AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(hint.clone())));
    }
    out
}

/// Sends one replayed history entry as a user or agent message chunk.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub fn replay_history(
    cx: &ConnectionTo<Client>,
    session_id: &SessionId,
    entry: &HistoryEntry,
) -> Result<(), Error> {
    let chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(entry.text.clone())));
    let update = match entry.role {
        HistoryRole::User => SessionUpdate::UserMessageChunk(chunk),
        HistoryRole::Agent => SessionUpdate::AgentMessageChunk(chunk),
    };
    cx.send_notification(SessionNotification::new(session_id.clone(), update))
}
