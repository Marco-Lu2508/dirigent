//! Routes of the conversation features (P1-A5) and of the session extras that native drivers serve.

use dirigent_types::AttachmentId;

/// Start the agent of a stored session again (lazy resume without a message). Body: [`crate::api::SessionRef`].
/// Response: [`crate::api::Ack`].
pub const RESUME_SESSION: &str = "/api/v1/sessions/resume";
/// Archive a session (stops its agent). Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const ARCHIVE_SESSION: &str = "/api/v1/sessions/archive";
/// Restore an archived session. Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const RESTORE_SESSION: &str = "/api/v1/sessions/restore";
/// Delete a session permanently. Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const DELETE_SESSION: &str = "/api/v1/sessions/delete";
/// Fork a session at a message. Body: [`crate::api::ForkRequest`]. Response: [`crate::api::ForkResponse`].
pub const FORK_SESSION: &str = "/api/v1/sessions/fork";
/// Compact the context: the driver's native compaction when `capabilities.compact`, else the agent's advertised
/// compaction command as a prompt. Body: [`crate::api::CompactRequest`]. Response: [`crate::api::Ack`].
pub const COMPACT_SESSION: &str = "/api/v1/sessions/compact";
/// Send a message into the running turn. Body: [`crate::api::SteerRequest`]. Response:
/// [`crate::api::SteerResponse`].
pub const STEER: &str = "/api/v1/sessions/steer";
/// Queue a message. Body: [`crate::api::QueueAddRequest`]. Response: [`crate::api::QueueResponse`].
pub const QUEUE_ADD: &str = "/api/v1/sessions/queue/add";
/// List or create a personal assistant. Body: [`crate::api::AssistantUpsertRequest`] for
/// create/update, empty object for list. Response: [`crate::api::AssistantList`].
pub const ASSISTANTS: &str = "/api/v1/assistants";
/// Delete a personal assistant. Body: [`crate::api::AssistantDeleteRequest`]. Response:
/// [`crate::api::Ack`].
pub const ASSISTANT_DELETE: &str = "/api/v1/assistants/delete";
/// Workspace checkpoints of a session. Body: [`crate::api::CheckpointListRequest`]. Response:
/// [`crate::api::CheckpointList`].
pub const CHECKPOINTS: &str = "/api/v1/sessions/checkpoints/list";
/// Roll a session workspace back to a checkpoint. Body: [`crate::api::CheckpointRollbackRequest`].
/// Response: [`crate::api::CheckpointRollbackResponse`].
pub const CHECKPOINT_ROLLBACK: &str = "/api/v1/sessions/checkpoints/rollback";
/// Edit a queued message. Body: [`crate::api::QueueUpdateRequest`]. Response: [`crate::api::QueueResponse`].
pub const QUEUE_UPDATE: &str = "/api/v1/sessions/queue/update";
/// Remove a queued message. Body: [`crate::api::QueueItemRef`]. Response: [`crate::api::QueueResponse`].
pub const QUEUE_REMOVE: &str = "/api/v1/sessions/queue/remove";
/// Reorder the queue. Body: [`crate::api::QueueReorderRequest`]. Response: [`crate::api::QueueResponse`].
pub const QUEUE_REORDER: &str = "/api/v1/sessions/queue/reorder";
/// Empty the queue. Body: [`crate::api::SessionRef`]. Response: [`crate::api::QueueResponse`].
pub const QUEUE_CLEAR: &str = "/api/v1/sessions/queue/clear";
/// Resume a paused queue. Body: [`crate::api::SessionRef`]. Response: [`crate::api::QueueResponse`].
pub const QUEUE_RESUME: &str = "/api/v1/sessions/queue/resume";
/// Upload an attachment: the raw bytes as body, the name in [`crate::ATTACHMENT_FILENAME_HEADER`]. Response:
/// [`dirigent_types::AttachmentMeta`].
pub const ATTACHMENT_UPLOAD: &str = "/api/v1/attachments/upload";
/// `GET` an attachment's bytes; template for [`attachment_path`].
pub const ATTACHMENT_GET: &str = "/api/v1/attachments/{id}";
/// Clear handled entries of the activity view. Body: [`crate::api::ActivityClearRequest`]. Response:
/// [`crate::api::Ack`].
pub const ACTIVITY_CLEAR: &str = "/api/v1/activity/clear";
/// Register a project. Body: [`crate::api::ProjectAddRequest`]. Response: [`dirigent_types::ProjectInfo`].
pub const PROJECT_ADD: &str = "/api/v1/projects/add";
/// Change a project. Body: [`crate::api::ProjectUpdateRequest`]. Response: [`dirigent_types::ProjectInfo`].
pub const PROJECT_UPDATE: &str = "/api/v1/projects/update";
/// Remove a project. Body: [`crate::api::ProjectRef`]. Response: [`crate::api::Ack`].
pub const PROJECT_REMOVE: &str = "/api/v1/projects/remove";
/// Create or change a project script. Body: [`crate::api::ScriptSaveRequest`]. Response:
/// [`dirigent_types::ProjectInfo`].
pub const SCRIPT_SAVE: &str = "/api/v1/projects/scripts/save";
/// Delete a project script. Body: [`crate::api::ScriptRef`]. Response: [`dirigent_types::ProjectInfo`].
pub const SCRIPT_DELETE: &str = "/api/v1/projects/scripts/delete";
/// Run a project script. Body: [`crate::api::ScriptRef`]. Response: [`dirigent_types::ScriptRun`].
pub const SCRIPT_RUN: &str = "/api/v1/projects/scripts/run";
/// Stop a script run. Body: [`crate::api::ScriptRunRef`]. Response: [`crate::api::Ack`].
pub const SCRIPT_STOP: &str = "/api/v1/projects/scripts/stop";
/// Buffered output of a run. Body: [`crate::api::ScriptOutputRequest`]. Response:
/// [`crate::api::ScriptOutputResponse`].
pub const SCRIPT_OUTPUT: &str = "/api/v1/projects/scripts/output";
/// Current settings. Body: empty object. Response: [`dirigent_types::Settings`].
pub const SETTINGS_GET: &str = "/api/v1/settings/get";
/// Change settings with a JSON merge patch. Body: [`crate::api::SettingsUpdateRequest`]. Response:
/// [`dirigent_types::Settings`].
pub const SETTINGS_UPDATE: &str = "/api/v1/settings/update";
/// Set a model, reasoning, mode or other control. Body: [`crate::api::SetControlRequest`]. Response:
/// [`crate::api::Ack`].
pub const SESSION_CONTROL: &str = "/api/v1/sessions/control";
/// Answer a question from the agent. Body: [`crate::api::QuestionAnswerRequest`]. Response: [`crate::api::Ack`].
pub const ANSWER_QUESTION: &str = "/api/v1/sessions/question";
/// Steer, cancel or delete a sub-agent. Body: [`crate::api::SubagentActionRequest`]. Response:
/// [`crate::api::Ack`].
pub const SUBAGENT_ACTION: &str = "/api/v1/sessions/subagent";
/// Goal, autonomy, refinement and heartbeat commands. Body: [`crate::api::ExtensionRequest`]. Response:
/// [`dirigent_types::ExtensionResult`].
pub const SESSION_EXTENSION: &str = "/api/v1/sessions/extension";
/// Export a session. Body: [`crate::api::ExportRequest`]. Response: [`crate::api::ExportResponse`].
pub const SESSION_EXPORT: &str = "/api/v1/sessions/export";
/// `GET` an export with its single-use token; template for [`export_path`].
pub const EXPORT_DOWNLOAD: &str = "/api/v1/exports/{token}";

/// The `GET` path of an attachment's bytes.
#[must_use]
pub fn attachment_path(id: &AttachmentId) -> String {
    format!("/api/v1/attachments/{id}")
}

/// The `GET` path of an export download.
#[must_use]
pub fn export_path(token: &str) -> String {
    format!("/api/v1/exports/{token}")
}
