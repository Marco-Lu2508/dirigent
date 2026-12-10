//! Spec types for step payloads: tool calls, plans, permissions, elicitation, usage and compaction.

use std::path::PathBuf;

use agent_client_protocol::v1::schema::{
    PermissionOptionKind, PlanEntryPriority, PlanEntryStatus, StopReason, ToolCallStatus, ToolKind,
};
use serde::Deserialize;

/// A structured question sent with `elicitation/create`, plus the permission used without form support.
#[derive(Debug, Clone, Deserialize)]
pub struct ElicitationSpec {
    /// Question shown to the user.
    pub message: String,
    /// Allowed answers; empty means free text.
    #[serde(default)]
    pub choices: Vec<String>,
    /// Permission request used when the client does not support elicitation forms.
    pub fallback: PermissionSpec,
}

/// A `fs/write_text_file` request to the client.
#[derive(Debug, Clone, Deserialize)]
pub struct WriteFileSpec {
    /// Absolute path the client is asked to write.
    pub path: PathBuf,
    /// Text the client is asked to write.
    pub content: String,
}

/// A `subagent_message` update carried in `_meta.dirigent`.
#[derive(Debug, Clone, Deserialize)]
pub struct SubagentMessageSpec {
    /// Sub-agent the message is about.
    pub subagent_id: String,
    /// `to_subagent` or `from_subagent`.
    pub direction: SubagentDirection,
    /// Message text.
    pub text: String,
}

/// Which way a sub-agent message goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentDirection {
    /// Main agent to sub-agent.
    ToSubagent,
    /// Sub-agent to main agent.
    FromSubagent,
}

/// A tool call announcement.
#[derive(Debug, Clone, Deserialize)]
pub struct ToolCallSpec {
    /// Tool call identifier, unique within the session.
    pub id: String,
    /// Human-readable title.
    pub title: String,
    /// Tool category; defaults to `other`.
    #[serde(default)]
    pub kind: ToolKind,
    /// Initial status; defaults to `pending`.
    #[serde(default)]
    pub status: ToolCallStatus,
}

/// A tool call update. Absent fields are left unchanged.
#[derive(Debug, Clone, Deserialize)]
pub struct ToolUpdateSpec {
    /// Identifier of the tool call being updated.
    pub id: String,
    /// New status, if any.
    #[serde(default)]
    pub status: Option<ToolCallStatus>,
    /// Text content to attach, if any.
    #[serde(default)]
    pub text: Option<String>,
    /// File diff to attach, if any.
    #[serde(default)]
    pub diff: Option<DiffSpec>,
}

/// A file diff attached to a tool call update.
#[derive(Debug, Clone, Deserialize)]
pub struct DiffSpec {
    /// Absolute path of the modified file.
    pub path: PathBuf,
    /// Previous content; `null` for new files.
    #[serde(default)]
    pub old_text: Option<String>,
    /// New content.
    pub new_text: String,
}

/// One entry of a plan.
#[derive(Debug, Clone, Deserialize)]
pub struct PlanEntrySpec {
    /// Task description.
    pub content: String,
    /// Relative importance.
    pub priority: PlanEntryPriority,
    /// Current status.
    pub status: PlanEntryStatus,
}

/// A permission request to the client.
#[derive(Debug, Clone, Deserialize)]
pub struct PermissionSpec {
    /// Tool call the permission is about.
    pub tool_call_id: String,
    /// Title shown to the user.
    pub title: String,
    /// Options offered to the user.
    pub options: Vec<PermissionOptionSpec>,
    /// Stop reason to end the turn with when a reject option is chosen.
    /// `None` means the scenario continues after a rejection.
    #[serde(default)]
    pub on_reject: Option<StopReason>,
}

/// One option of a permission request.
#[derive(Debug, Clone, Deserialize)]
pub struct PermissionOptionSpec {
    /// Option identifier returned by the client.
    pub id: String,
    /// Label shown to the user.
    pub name: String,
    /// Kind of option.
    pub kind: PermissionOptionKind,
}

/// Status of a compaction step.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionState {
    /// Compaction has started.
    InProgress,
    /// Compaction finished.
    Completed,
    /// Compaction failed.
    Failed,
}

/// Token usage numbers sent as `usage_update`.
#[derive(Debug, Clone, Deserialize)]
pub struct UsageSpec {
    /// Tokens used so far.
    pub used: u64,
    /// Context window size in tokens.
    pub size: u64,
    /// Optional cost; the `cost` key is omitted from the update when absent.
    #[serde(default)]
    pub cost: Option<CostSpec>,
}

/// A cost in a currency.
#[derive(Debug, Clone, Deserialize)]
pub struct CostSpec {
    /// Amount of money.
    pub amount: f64,
    /// Currency code.
    pub currency: String,
}

/// A context compaction sent as `compaction_update` frames.
#[derive(Debug, Clone, Deserialize)]
pub struct CompactionSpec {
    /// Agent-owned compaction id.
    pub id: String,
    /// Status of this step.
    pub status: CompactionState,
    /// Summary text, sent with the final frame.
    #[serde(default)]
    pub summary: Option<String>,
}
