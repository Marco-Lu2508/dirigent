//! Paths of the HTTP API. All commands are `POST` with a JSON body unless noted.

/// `GET`: liveness probe, no authentication. Returns `ok`.
pub const HEALTH: &str = "/healthz";
/// Exchange the access token for a session cookie. Body: [`crate::api::PairRequest`].
pub const PAIR: &str = "/api/v1/pair";
/// End the browser session. Body: empty object.
pub const LOGOUT: &str = "/api/v1/logout";
/// Server info, CSRF token, agents and sessions. Body: empty object.
pub const BOOTSTRAP: &str = "/api/v1/bootstrap";
/// Configured agents. Body: empty object. Response: [`crate::api::AgentsResponse`].
pub const LIST_AGENTS: &str = "/api/v1/agents/list";
/// Sessions. Body: empty object. Response: [`crate::api::SessionsResponse`].
pub const LIST_SESSIONS: &str = "/api/v1/sessions/list";
/// Start a session. Body: [`crate::api::CreateSessionRequest`]. Response: [`dirigent_types::SessionInfo`].
pub const CREATE_SESSION: &str = "/api/v1/sessions/create";
/// Full transcript of a session. Body: [`crate::api::SessionRef`]. Response: [`crate::api::TranscriptResponse`].
pub const GET_TRANSCRIPT: &str = "/api/v1/sessions/transcript";
/// Send a prompt. Body: [`crate::api::PromptRequest`]. Response: [`crate::api::Ack`].
pub const PROMPT: &str = "/api/v1/sessions/prompt";
/// Cancel the running turn. Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const CANCEL: &str = "/api/v1/sessions/cancel";
/// Answer a permission request. Body: [`crate::api::PermissionAnswerRequest`]. Response: [`crate::api::Ack`].
pub const ANSWER_PERMISSION: &str = "/api/v1/sessions/permission";
/// Rename a session. Body: [`crate::api::RenameSessionRequest`]. Response: [`crate::api::Ack`].
pub const RENAME_SESSION: &str = "/api/v1/sessions/rename";
/// Close a session and stop its agent. Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const CLOSE_SESSION: &str = "/api/v1/sessions/close";
/// Syntax-highlight a code block. Body: [`crate::api::HighlightRequest`]. Response: [`crate::api::HighlightResponse`].
pub const HIGHLIGHT: &str = "/api/v1/highlight";
/// `GET`, upgrades to the event WebSocket.
pub const EVENTS: &str = "/api/v1/events";
