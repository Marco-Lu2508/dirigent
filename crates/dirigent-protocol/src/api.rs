//! Request and response bodies of the HTTP commands.

use dirigent_types::{AgentId, AgentInfo, PermissionRequestId, SessionId, SessionInfo, TranscriptItem};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::PAIR`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    /// The access token printed by the server at start-up or configured by the operator.
    pub token: String,
}

/// Response of [`crate::routes::BOOTSTRAP`]: everything the UI needs to render its first screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapResponse {
    /// Server version (semver).
    pub server_version: String,
    /// [`crate::PROTOCOL_VERSION`] of the server.
    pub protocol_version: u32,
    /// Token for the [`crate::CSRF_HEADER`] header.
    pub csrf_token: String,
    /// Configured agents.
    pub agents: Vec<AgentInfo>,
    /// Known sessions, most recently updated first.
    pub sessions: Vec<SessionInfo>,
    /// Current event sequence number; subscribe to events from here.
    pub event_seq: u64,
}

/// Response of [`crate::routes::LIST_AGENTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsResponse {
    /// Configured agents.
    pub agents: Vec<AgentInfo>,
}

/// Response of [`crate::routes::LIST_SESSIONS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionsResponse {
    /// Sessions, most recently updated first.
    pub sessions: Vec<SessionInfo>,
}

/// Body of [`crate::routes::CREATE_SESSION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSessionRequest {
    /// Agent to run.
    pub agent_id: AgentId,
    /// Working directory; the server's default workspace when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Body for commands that only name a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRef {
    /// The session.
    pub session_id: SessionId,
}

/// Response of [`crate::routes::GET_TRANSCRIPT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptResponse {
    /// The session.
    pub session: SessionInfo,
    /// Its items.
    pub items: Vec<TranscriptItem>,
    /// Event sequence number the transcript reflects; apply only events after it.
    pub event_seq: u64,
}

/// Body of [`crate::routes::PROMPT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptRequest {
    /// The session.
    pub session_id: SessionId,
    /// Prompt text.
    pub text: String,
}

/// Body of [`crate::routes::ANSWER_PERMISSION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionAnswerRequest {
    /// The session.
    pub session_id: SessionId,
    /// The request being answered.
    pub request_id: PermissionRequestId,
    /// The chosen option; `None` cancels the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
}

/// Body of [`crate::routes::RENAME_SESSION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameSessionRequest {
    /// The session.
    pub session_id: SessionId,
    /// New title.
    pub title: String,
}

/// Body of [`crate::routes::HIGHLIGHT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightRequest {
    /// The source code, at most 256 KiB.
    pub code: String,
    /// Language token or file extension, for example `rust` or `py`. Unknown values are not an error.
    pub language: String,
}

/// Response of [`crate::routes::HIGHLIGHT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightResponse {
    /// HTML of the code's contents (no `<pre>` wrapper). Every source character is HTML-escaped; token colours
    /// are CSS classes, never inline styles.
    pub html: String,
}

/// Success without a payload.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    /// Always `true`.
    pub ok: bool,
}

impl Ack {
    /// The one success value.
    pub const OK: Self = Self { ok: true };
}

/// Machine-readable error category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// Not paired or the session cookie expired (HTTP 401).
    Unauthorized,
    /// CSRF token missing or wrong, or origin not allowed (HTTP 403).
    Forbidden,
    /// Unknown session, agent or request (HTTP 404).
    NotFound,
    /// Malformed request (HTTP 400).
    BadRequest,
    /// The request conflicts with the session's state, for example a prompt while a turn runs (HTTP 409).
    Conflict,
    /// Too many attempts (HTTP 429).
    RateLimited,
    /// The agent could not be started or crashed (HTTP 502).
    AgentUnavailable,
    /// Anything else (HTTP 500).
    Internal,
}

/// Error body returned with every non-2xx response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// Category.
    pub code: ErrorCode,
    /// Human-readable message, safe to show; never contains secrets.
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_fields_are_omitted() {
        let body = CreateSessionRequest { agent_id: AgentId::new("fake"), cwd: None };
        assert_eq!(serde_json::to_string(&body).unwrap(), r#"{"agent_id":"fake"}"#);
        let parsed: PermissionAnswerRequest =
            serde_json::from_str(r#"{"session_id":"s","request_id":"p"}"#).unwrap();
        assert_eq!(parsed.option_id, None);
    }
}
