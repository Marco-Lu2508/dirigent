//! Wire types of the command-line client: a request to ask an agent a question and the answer that names the session and
//! turn to follow. The client then reads the event stream; no event type of its own exists.

use serde::{Deserialize, Serialize};

/// Body of the CLI ask route: one prompt for one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskRequest {
    /// Agent to ask, by identifier.
    pub agent: String,
    /// Prompt text.
    pub prompt: String,
    /// Existing session to continue; `None` starts a new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Model for a new session; `None` uses the agent's default model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Response of the CLI ask route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskResponse {
    /// The session the prompt went to.
    pub session: String,
    /// The turn the prompt started; the client filters the event stream by it.
    pub turn: String,
}
