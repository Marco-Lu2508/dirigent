//! Bodies of the simpler ACP handlers, kept out of `agent::serve` so that function stays readable.

use std::sync::atomic::Ordering;
use std::time::Duration;

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    InitializeRequest, InitializeResponse, PromptRequest, ResumeSessionRequest, ResumeSessionResponse,
    SessionUpdate, SetSessionConfigOptionRequest, SetSessionConfigOptionResponse, SetSessionModeRequest,
};
use agent_client_protocol::{Client, Error};
use tokio::sync::watch;

use crate::agent::Shared;
use crate::runner::Turn;
use crate::{controls, login, session};

/// Answers `initialize`: waits `initialize_delay_ms`, records the client capabilities, lists agent capabilities
/// and authentication methods.
pub async fn initialize(shared: &Shared, req: &InitializeRequest) -> InitializeResponse {
    if let Some(grandchild) = &shared.scenario.grandchild
        && let Err(error) = crate::scenario::grandchild::start(grandchild)
    {
        eprintln!("dirigent-fake-agent: could not start the grandchild: {error}");
    }
    let delay = shared.scenario.initialize_delay_ms;
    if delay > 0 {
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
    let caps = &req.client_capabilities;
    let form = caps.elicitation.as_ref().and_then(|e| e.form.as_ref()).is_some();
    shared.form_supported.store(form, Ordering::Relaxed);
    let compaction = caps.session.as_ref().and_then(|s| s.compaction.as_ref()).is_some();
    shared.compaction_supported.store(compaction, Ordering::Relaxed);
    shared.terminal_auth_supported.store(caps.auth.terminal, Ordering::Relaxed);
    InitializeResponse::new(req.protocol_version)
        .agent_capabilities(login::agent_capabilities(&shared.scenario))
        .auth_methods(login::auth_methods(&shared.scenario, caps.auth.terminal))
        .agent_info(agent_client_protocol::v1::schema::Implementation::new("dirigent-fake-agent", "0.1.0"))
}

/// Handles `session/resume`.
///
/// # Errors
/// Returns `method_not_found` without the `resume` capability and an internal error when `fail_resume` is set.
pub fn resume(
    shared: &Shared,
    cx: &ConnectionTo<Client>,
    req: &ResumeSessionRequest,
) -> Result<ResumeSessionResponse, Error> {
    if !shared.scenario.capabilities.resume {
        return Err(Error::method_not_found());
    }
    if shared.scenario.fail_resume {
        return Err(Error::internal_error().data("resume failed"));
    }
    let id = req.session_id.to_string();
    let state = controls::new_session(&shared.scenario, &format!("resume:{id}"), "");
    if let Ok(mut sessions) = shared.sessions.lock() {
        sessions.insert(id, state);
    }
    session::announce(cx, &req.session_id, &shared.scenario, false)?;
    Ok(ResumeSessionResponse::new())
}

/// Handles `session/set_mode`: stores the new mode of a known session.
pub fn set_mode(shared: &Shared, req: &SetSessionModeRequest) {
    if let Ok(mut sessions) = shared.sessions.lock()
        && let Some(state) = sessions.get_mut(&req.session_id.to_string())
    {
        state.mode = req.mode_id.to_string();
    }
}

/// Handles `session/set_config_option`: stores the value and answers with the full option list.
///
/// # Errors
/// Returns `invalid_params` for an unknown session.
pub fn set_config(
    shared: &Shared,
    req: &SetSessionConfigOptionRequest,
) -> Result<SetSessionConfigOptionResponse, Error> {
    let mut sessions = shared.sessions.lock().map_err(|_| Error::internal_error())?;
    let state = sessions.get_mut(&req.session_id.to_string()).ok_or_else(Error::invalid_params)?;
    controls::apply_config(state, req);
    Ok(controls::config_response(&shared.scenario, state))
}

/// Builds the [`Turn`] that runs a prompt, plus the `config_option_update` to send after it.
pub fn prepare_turn(
    shared: &Shared,
    cx: &ConnectionTo<Client>,
    req: &PromptRequest,
    cancel: watch::Receiver<bool>,
) -> (Turn, Option<SessionUpdate>) {
    let key = req.session_id.to_string();
    let state = shared.sessions.lock().ok().and_then(|s| s.get(&key).cloned());
    let turn = Turn {
        cx: cx.clone().into(),
        session_id: req.session_id.clone(),
        chunk_delay: Duration::from_millis(shared.scenario.chunk_delay_ms),
        cancel,
        next_message: 0,
        form_supported: shared.form_supported.load(Ordering::Relaxed),
        compaction_supported: shared.compaction_supported.load(Ordering::Relaxed),
        vars: controls::turn_vars(state.as_ref(), &key, &req.prompt),
        echo: state.as_ref().and_then(|s| controls::echo_suffix(&shared.scenario, s)),
    };
    let update = state.as_ref().and_then(|s| controls::state_update(&shared.scenario, s));
    (turn, update)
}
