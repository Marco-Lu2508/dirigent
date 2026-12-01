//! Restoring an earlier agent session: `session/resume`, else `session/load` with the replay muted, else a new one.

use std::sync::atomic::Ordering;

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    InitializeResponse, LoadSessionRequest, ResumeSessionRequest, SessionId,
};
use agent_client_protocol::{Agent, Error};

use crate::connection::AUTH_REQUIRED_CODE;
use crate::controls;
use crate::shared::Shared;

/// The agent call that restored a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeVia {
    /// `session/resume`: the agent restores its state without replaying the conversation.
    Resume,
    /// `session/load`: the agent replays the conversation, which the client discards.
    Load,
}

/// What became of a requested resume, see [`crate::AcpSession::start_resuming`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeOutcome {
    /// The agent session with the requested id is running again.
    Restored {
        /// The call that did it.
        via: ResumeVia,
    },
    /// The agent could not restore it; a new agent session runs instead.
    Fresh {
        /// Why: the agent's error message, or that it supports neither call.
        reason: String,
    },
}

/// Restores `wanted` with the best call the agent announces. An error of the restore calls leads to `session/new`
/// and [`ResumeOutcome::Fresh`]; only an error of `session/new` itself, or the authentication-required code, is
/// returned.
pub(crate) async fn restore(
    cx: &ConnectionTo<Agent>,
    shared: &Shared,
    init: &InitializeResponse,
    wanted: String,
) -> Result<(SessionId, ResumeOutcome), Error> {
    let id = SessionId::new(wanted);
    let caps = &init.agent_capabilities;
    let attempt = if caps.session_capabilities.resume.is_some() {
        let request = ResumeSessionRequest::new(id.clone(), shared.cwd.clone());
        Some((
            ResumeVia::Resume,
            cx.send_request(request)
                .block_task()
                .await
                .map(|r| controls::remember(shared, r.modes, r.config_options)),
        ))
    } else if caps.load_session {
        // The replayed history must not reach the consumer: mute until the agent has answered.
        shared.muted.store(true, Ordering::SeqCst);
        let request = LoadSessionRequest::new(id.clone(), shared.cwd.clone());
        let loaded = cx
            .send_request(request)
            .block_task()
            .await
            .map(|r| controls::remember(shared, r.modes, r.config_options));
        shared.muted.store(false, Ordering::SeqCst);
        Some((ResumeVia::Load, loaded))
    } else {
        None
    };
    let reason = match attempt {
        Some((via, Ok(()))) => return Ok((id, ResumeOutcome::Restored { via })),
        Some((_, Err(error))) if i32::from(error.code) == AUTH_REQUIRED_CODE => return Err(error),
        Some((_, Err(error))) => describe(&error),
        None => "the agent supports neither session/resume nor session/load".to_owned(),
    };
    let created = controls::new_session(cx, shared).await?;
    Ok((created, ResumeOutcome::Fresh { reason }))
}

/// The agent's message of an error, with its data when that is a string.
fn describe(error: &Error) -> String {
    match &error.data {
        Some(serde_json::Value::String(data)) => format!("{}: {data}", error.message),
        _ => error.message.clone(),
    }
}
