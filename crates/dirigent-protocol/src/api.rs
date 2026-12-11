//! Request and response bodies of the HTTP commands. Every body is also re-exported at this module's root.
//!
//! Compatibility: fields added after P0 are `#[serde(default)]`, so an older client's body still decodes and an
//! older response still parses.

mod admin;
mod assistants;
mod browser;
mod canvas;
mod capabilities;
mod catalog;
mod chat;
mod checkpoints;
mod conversation;
mod error;
mod files;
mod forge;
mod git;
mod git_merge;
mod git_ops;
mod git_stash;
mod history;
mod logs;
mod media;
mod orch;
mod push;
mod sched;
mod search;
mod term;
#[cfg(test)]
mod tests;
mod usage;

pub use admin::*;
pub use assistants::*;
pub use browser::*;
pub use canvas::*;
pub use capabilities::*;
pub use catalog::*;
pub use chat::*;
pub use checkpoints::*;
pub use conversation::*;
pub use error::{ApiError, ErrorCode};
pub use files::*;
pub use forge::*;
pub use git::*;
pub use git_merge::*;
pub use git_ops::*;
pub use git_stash::*;
pub use history::*;
pub use logs::*;
pub use media::*;
pub use orch::*;
pub use push::*;
pub use sched::*;
pub use search::*;
pub use term::*;
pub use usage::*;

use dirigent_types::{
    AgentBinding, AgentId, AgentInfo, AttachmentId, PermissionRequestId, ProjectId, ProjectInfo, ScriptRun,
    SessionDetail, SessionId, SessionInfo, Settings, TranscriptItem,
};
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
    /// Active (not archived) sessions, most recently updated first.
    pub sessions: Vec<SessionInfo>,
    /// Current event sequence number; subscribe to events from here.
    pub event_seq: u64,
    /// Registered projects.
    #[serde(default)]
    pub projects: Vec<ProjectInfo>,
    /// The settings document.
    #[serde(default)]
    pub settings: Settings,
    /// Script runs the server still holds (running and recently ended).
    #[serde(default)]
    pub runs: Vec<ScriptRun>,
    /// The browser session of this paired client (P4): the key of its tabs, takeover and annotations. The server derives
    /// it from the pairing, a client cannot choose it. Empty when [`BootstrapResponse::browser_available`] is false.
    #[serde(default)]
    pub browser_session: String,
    /// Whether the server runs a headless browser service at all. False when no browser is wired in — the UI then
    /// shows the unavailable state instead of dead controls. Default false for older payloads.
    #[serde(default)]
    pub browser_available: bool,
    /// Why no browser is available (a fixed reason, no path or secret), when [`BootstrapResponse::browser_available`]
    /// is false; `None` when a browser service is wired in.
    #[serde(default)]
    pub browser_unavailable_reason: Option<String>,
}

/// Response of [`crate::routes::LIST_AGENTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsResponse {
    /// Configured agents.
    pub agents: Vec<AgentInfo>,
}

/// Body of [`crate::routes::LIST_SESSIONS`]; `{}` lists active sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListSessionsRequest {
    /// List archived sessions instead of active ones.
    pub archived: bool,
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
    /// Working directory; the project's folder, else the server's default workspace, when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Project the session belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Run in a sandbox container (`true`) or on the host (`false`); `None` follows the settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<bool>,
    /// Agent profile to run under; `None` is the agent's default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Continue a session the agent already has (one started elsewhere, a roster entry, a saved session).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<AgentBinding>,
}

impl CreateSessionRequest {
    /// A request for `agent_id` with every option left to the server.
    pub fn new(agent_id: impl Into<AgentId>) -> Self {
        Self {
            agent_id: agent_id.into(),
            cwd: None,
            project_id: None,
            sandbox: None,
            profile: None,
            resume: None,
        }
    }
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
    /// Event sequence number the transcript and the detail reflect; apply only events after it.
    pub event_seq: u64,
    /// Capabilities, commands, usage, queue, controls and extras of the session.
    #[serde(default)]
    pub detail: SessionDetail,
}

/// Body of [`crate::routes::PROMPT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptRequest {
    /// The session.
    pub session_id: SessionId,
    /// Prompt text.
    pub text: String,
    /// Uploaded attachments to send with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentId>,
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
