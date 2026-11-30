//! Item payloads of P0: tool calls, plans, permission requests and notices.

use serde::{Deserialize, Serialize};

use crate::event::ToolCallUpdate;
use crate::ids::{PermissionRequestId, ToolCallId};

/// What a tool call does. Mirrors ACP's tool kinds; the UI picks icons from it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    /// Reads files or data.
    Read,
    /// Modifies files.
    Edit,
    /// Deletes files.
    Delete,
    /// Moves or renames files.
    Move,
    /// Searches.
    Search,
    /// Runs commands or code.
    Execute,
    /// Internal reasoning or planning.
    Think,
    /// Fetches external data.
    Fetch,
    /// Switches the agent's mode.
    SwitchMode,
    /// Anything else.
    #[default]
    Other,
}

/// Progress of a tool call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCallStatus {
    /// Announced, not started (for example waiting for permission).
    #[default]
    Pending,
    /// Running.
    InProgress,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
}

/// Content a tool call produced or shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// Plain or Markdown text.
    Text {
        /// The text.
        text: String,
    },
    /// A file change.
    Diff {
        /// Path of the changed file.
        path: String,
        /// Content before the change; `None` for a new file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        old_text: Option<String>,
        /// Content after the change.
        new_text: String,
    },
    /// Output of a terminal the agent created.
    Terminal {
        /// The terminal's identifier.
        terminal_id: String,
    },
}

/// A file location a tool call touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolLocation {
    /// File path.
    pub path: String,
    /// Optional 1-based line number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// A tool call as shown in the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Identifier reported by the agent.
    pub id: ToolCallId,
    /// Human-readable title.
    pub title: String,
    /// Kind of tool.
    pub kind: ToolKind,
    /// Progress.
    pub status: ToolCallStatus,
    /// Produced content.
    #[serde(default)]
    pub content: Vec<ToolContent>,
    /// Files involved.
    #[serde(default)]
    pub locations: Vec<ToolLocation>,
    /// Raw input the agent passed to the tool, if it shared it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<serde_json::Value>,
}

impl ToolCall {
    pub(crate) fn apply_update(&mut self, update: &ToolCallUpdate) {
        if let Some(title) = &update.title {
            title.clone_into(&mut self.title);
        }
        if let Some(kind) = update.kind {
            self.kind = kind;
        }
        if let Some(status) = update.status {
            self.status = status;
        }
        // ACP semantics: a content or locations collection in an update replaces the previous one.
        if let Some(content) = &update.content {
            content.clone_into(&mut self.content);
        }
        if let Some(locations) = &update.locations {
            locations.clone_into(&mut self.locations);
        }
        if let Some(raw_input) = &update.raw_input {
            self.raw_input = Some(raw_input.clone());
        }
    }
}

/// Priority of a plan entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryPriority {
    /// High priority.
    High,
    /// Medium priority.
    Medium,
    /// Low priority.
    Low,
}

/// Status of a plan entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanEntryStatus {
    /// Not started.
    Pending,
    /// Being worked on.
    InProgress,
    /// Done.
    Completed,
}

/// One step of the agent's plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEntry {
    /// What the step does.
    pub content: String,
    /// Its priority.
    pub priority: PlanEntryPriority,
    /// Its status.
    pub status: PlanEntryStatus,
}

/// Kind of a permission option, so the UI can colour allow and reject choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionOptionKind {
    /// Allow this once.
    AllowOnce,
    /// Allow from now on.
    AllowAlways,
    /// Reject this once.
    RejectOnce,
    /// Reject from now on.
    RejectAlways,
}

/// One choice offered in a permission request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOption {
    /// Identifier sent back when the user picks it.
    pub id: String,
    /// Label.
    pub name: String,
    /// Allow or reject, once or always.
    pub kind: PermissionOptionKind,
}

/// How a permission request was answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PermissionResolution {
    /// The user picked an option.
    Selected {
        /// The chosen option.
        option_id: String,
    },
    /// The request was cancelled (turn cancelled or dialog dismissed).
    Cancelled,
}

/// A permission request from the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionRequest {
    /// Identifier used to answer it.
    pub id: PermissionRequestId,
    /// The tool call it is about, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<ToolCallId>,
    /// What the agent wants to do.
    pub title: String,
    /// The choices.
    pub options: Vec<PermissionOption>,
    /// The answer, once given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<PermissionResolution>,
}

/// Severity of a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    /// Informational.
    Info,
    /// Something the user should look at.
    Warning,
    /// An error.
    Error,
}
