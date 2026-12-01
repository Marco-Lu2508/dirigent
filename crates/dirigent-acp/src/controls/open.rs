//! Opening a session so that its controls are read: `session/new` goes out as an untyped message, because the
//! legacy `models` field is not part of the typed response; both views come from the one answer.

use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    NewSessionRequest, NewSessionResponse, SessionConfigOption, SessionId, SessionModeState,
};
use agent_client_protocol::{Agent, Error, UntypedMessage};
use serde_json::Value;

use super::parse_legacy_models;
use crate::shared::{Shared, lock};

/// Sends `session/new` and remembers the controls of the answer. Errors keep the agent's code (authentication).
pub(crate) async fn new_session(cx: &ConnectionTo<Agent>, shared: &Shared) -> Result<SessionId, Error> {
    let message = UntypedMessage::new("session/new", NewSessionRequest::new(shared.cwd.clone()))?;
    let raw: Value = cx.send_request(message).block_task().await?;
    let typed: NewSessionResponse = serde_json::from_value(raw.clone())?;
    lock(&shared.controls).init(typed.modes, typed.config_options, parse_legacy_models(&raw));
    Ok(typed.session_id)
}

/// Remembers the controls of a `session/load` or `session/resume` answer.
pub(crate) fn remember(
    shared: &Shared,
    modes: Option<SessionModeState>,
    options: Option<Vec<SessionConfigOption>>,
) {
    lock(&shared.controls).init(modes, options, None);
}
