//! Legacy `models` support: an untyped `session/new` answer carrying `models`, and `session/set_model`.
//!
//! The typed ACP schema has no `models` field, so these two methods go through the untyped dispatch path.

use agent_client_protocol::v1::schema::NewSessionRequest;
use agent_client_protocol::v1::{ConnectionTo, Dispatch};
use agent_client_protocol::{Client, Error, Handled};

use crate::agent::Shared;
use crate::{controls, session};

/// Answers `session/new` with the extra `models` field and handles `session/set_model`.
///
/// Every other message, and both methods when the scenario has no `legacy_models`, is passed on to the typed
/// handlers (`Handled::No`).
///
/// # Errors
/// Returns an error if the response cannot be built or sent.
pub fn handle(
    shared: &Shared,
    message: Dispatch,
    cx: &ConnectionTo<Client>,
) -> Result<Handled<Dispatch>, Error> {
    log_request(shared, &message);
    let has_models = shared.scenario.controls.as_ref().is_some_and(|c| c.legacy_models.is_some());
    if !has_models {
        return Ok(Handled::No { message, retry: false });
    }
    match message {
        Dispatch::Request(req, responder) if req.method() == "session/new" => {
            let result = new_session(shared, cx, &req.params);
            responder.respond_with_result(result)?;
            Ok(Handled::Yes)
        }
        Dispatch::Request(req, responder) if req.method() == "session/set_model" => {
            let result = set_model(shared, &req.params);
            responder.respond_with_result(result)?;
            Ok(Handled::Yes)
        }
        other => Ok(Handled::No { message: other, retry: false }),
    }
}

fn new_session(
    shared: &Shared,
    cx: &ConnectionTo<Client>,
    params: &serde_json::Value,
) -> Result<serde_json::Value, Error> {
    let req: NewSessionRequest =
        serde_json::from_value(params.clone()).map_err(|_| Error::invalid_params())?;
    let response = session::create(shared, cx, &req.cwd.display().to_string())?;
    let id = response.session_id.to_string();
    let stored = shared.sessions.lock().ok().and_then(|s| s.get(&id).cloned()).unwrap_or_default();
    controls::raw_new_session(&response, &shared.scenario, &stored)
}

fn set_model(shared: &Shared, params: &serde_json::Value) -> Result<serde_json::Value, Error> {
    let field = |name: &str| params.get(name).and_then(serde_json::Value::as_str).map(str::to_owned);
    let (Some(session_id), Some(model_id)) = (field("sessionId"), field("modelId")) else {
        return Err(Error::invalid_params());
    };
    let mut sessions = shared.sessions.lock().map_err(|_| Error::internal_error())?;
    controls::set_legacy_model(&shared.scenario, sessions.get_mut(&session_id), &model_id)?;
    Ok(serde_json::json!({}))
}

/// Appends the method of a `session/set_*` request to the scenario's `request_log`, when it names one.
fn log_request(shared: &Shared, message: &Dispatch) {
    let Some(path) = shared.scenario.controls.as_ref().and_then(|c| c.request_log.as_ref()) else {
        return;
    };
    if let Dispatch::Request(req, _) = message
        && req.method().starts_with("session/set_")
        && let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        use std::io::Write;
        // A failed write only loses a log line of a test helper.
        let _ = writeln!(file, "{}", req.method());
    }
}
