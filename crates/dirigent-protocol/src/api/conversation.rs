//! Bodies of the conversation routes (queue, steer, fork, attachments, activity, projects, settings) and of the
//! session extras (controls, questions, sub-agents, extensions, export).

use dirigent_types::{
    AttachmentId, ControlValue, ExportFormat, ExtensionCommand, MessageId, ProjectId, QuestionId,
    QuestionResolution, QueueItemId, QueueState, ScriptId, ScriptKind, ScriptRun, ScriptRunId, SessionId,
    SessionInfo, SteerMode, SubagentAction,
};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::COMPACT_SESSION`]; a plain [`crate::api::SessionRef`] body also decodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactRequest {
    /// The session.
    pub session_id: SessionId,
    /// What the summary should keep; only native compaction (`capabilities.compact`) takes instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

/// Body of [`crate::routes::STEER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteerRequest {
    /// The session.
    pub session_id: SessionId,
    /// The message.
    pub text: String,
    /// Uploaded attachments to send with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentId>,
}

/// Response of [`crate::routes::STEER`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteerResponse {
    /// How the message reached the agent.
    pub mode: SteerMode,
}

/// Body of [`crate::routes::QUEUE_ADD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueAddRequest {
    /// The session.
    pub session_id: SessionId,
    /// The message.
    pub text: String,
    /// Uploaded attachments to send with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentId>,
}

/// Body of [`crate::routes::QUEUE_UPDATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueUpdateRequest {
    /// The session.
    pub session_id: SessionId,
    /// The item.
    pub item_id: QueueItemId,
    /// New text.
    pub text: String,
}

/// Body of [`crate::routes::QUEUE_REMOVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueItemRef {
    /// The session.
    pub session_id: SessionId,
    /// The item.
    pub item_id: QueueItemId,
}

/// Body of [`crate::routes::QUEUE_REORDER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueReorderRequest {
    /// The session.
    pub session_id: SessionId,
    /// Every item id, in the new order.
    pub order: Vec<QueueItemId>,
}

/// Response of the queue routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueResponse {
    /// The queue after the change.
    pub queue: QueueState,
}

/// Where a fork starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ForkAnchor {
    /// Up to and including this agent reply.
    AfterReply {
        /// The reply.
        message_id: MessageId,
    },
    /// Everything before this user message; its text prefills the composer.
    BeforeMessage {
        /// The user message.
        message_id: MessageId,
    },
}

/// Body of [`crate::routes::FORK_SESSION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkRequest {
    /// The source session.
    pub session_id: SessionId,
    /// Where the fork starts.
    pub anchor: ForkAnchor,
}

/// Response of [`crate::routes::FORK_SESSION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkResponse {
    /// The new session.
    pub session: SessionInfo,
    /// Text for the composer (the edited message of a `BeforeMessage` fork).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefill: Option<String>,
}

/// Body of [`crate::routes::ACTIVITY_CLEAR`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivityClearRequest {
    /// Sessions to clear; empty clears every handled entry.
    pub session_ids: Vec<SessionId>,
}

/// Body of [`crate::routes::PROJECT_ADD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAddRequest {
    /// Absolute folder path.
    pub path: String,
    /// Name; the folder name when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Body of [`crate::routes::PROJECT_UPDATE`]; `None` keeps a field, an empty string clears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectUpdateRequest {
    /// The project.
    pub project_id: ProjectId,
    /// New name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// New colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// New default agent id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_agent: Option<String>,
    /// New position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<i64>,
}

/// Body of [`crate::routes::PROJECT_REMOVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRef {
    /// The project.
    pub project_id: ProjectId,
}

/// Body of [`crate::routes::SCRIPT_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSaveRequest {
    /// The project.
    pub project_id: ProjectId,
    /// The script to change; `None` creates one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_id: Option<ScriptId>,
    /// Setup or run.
    pub kind: ScriptKind,
    /// Name.
    pub name: String,
    /// Command line.
    pub command: String,
}

/// Body of [`crate::routes::SCRIPT_DELETE`] and [`crate::routes::SCRIPT_RUN`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRef {
    /// The project.
    pub project_id: ProjectId,
    /// The script.
    pub script_id: ScriptId,
}

/// Body of [`crate::routes::SCRIPT_STOP`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRunRef {
    /// The run.
    pub run_id: ScriptRunId,
}

/// Body of [`crate::routes::SCRIPT_OUTPUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptOutputRequest {
    /// The run.
    pub run_id: ScriptRunId,
    /// Offset to read from.
    #[serde(default)]
    pub since: u64,
}

/// Response of [`crate::routes::SCRIPT_OUTPUT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptOutputResponse {
    /// The run.
    pub run: ScriptRun,
    /// Offset of `text`; later than `since` when older output was dropped.
    pub offset: u64,
    /// Buffered output from `offset` on.
    pub text: String,
}

/// Body of [`crate::routes::SETTINGS_UPDATE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsUpdateRequest {
    /// An RFC 7386 JSON merge patch against the current settings.
    pub patch: serde_json::Value,
}

/// Body of [`crate::routes::SESSION_CONTROL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetControlRequest {
    /// The session.
    pub session_id: SessionId,
    /// The control.
    pub control_id: String,
    /// The new value.
    pub value: ControlValue,
}

/// Body of [`crate::routes::ANSWER_QUESTION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswerRequest {
    /// The session.
    pub session_id: SessionId,
    /// The question.
    pub request_id: QuestionId,
    /// The answer.
    pub answer: QuestionResolution,
}

/// Body of [`crate::routes::SUBAGENT_ACTION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubagentActionRequest {
    /// The session.
    pub session_id: SessionId,
    /// The sub-agent.
    pub subagent_id: String,
    /// What to do.
    pub action: SubagentAction,
}

/// Body of [`crate::routes::SESSION_EXTENSION`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionRequest {
    /// The session.
    pub session_id: SessionId,
    /// The command.
    pub command: ExtensionCommand,
}

/// Body of [`crate::routes::SESSION_EXPORT`]. The server chooses the file's place, never the client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportRequest {
    /// The session.
    pub session_id: SessionId,
    /// The format.
    pub format: ExportFormat,
}

/// Response of [`crate::routes::SESSION_EXPORT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportResponse {
    /// Download path with a single-use token, valid for ten minutes ([`crate::routes::export_path`]).
    pub url: String,
}
