//! Agent messages. Decoded by hand from `serde_json::Value`, so one malformed message yields an error for that
//! message only, and unknown roles or blocks are kept rather than rejected.

use serde_json::Value;

use super::WireError;

/// Message role. Unknown roles keep their text in `Other`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    /// A user message.
    User,
    /// An assistant message.
    Assistant,
    /// A tool result.
    ToolResult,
    /// A user bash execution.
    BashExecution,
    /// A custom message.
    Custom,
    /// A branch summary.
    BranchSummary,
    /// A compaction summary.
    CompactionSummary,
    /// A role this mirror does not know.
    Other(String),
}

impl Role {
    fn from_wire(role: &str) -> Self {
        match role {
            "user" => Self::User,
            "assistant" => Self::Assistant,
            "toolResult" => Self::ToolResult,
            "bashExecution" => Self::BashExecution,
            "custom" => Self::Custom,
            "branchSummary" => Self::BranchSummary,
            "compactionSummary" => Self::CompactionSummary,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// Message content: a plain string (scripted engine) or a list of blocks (faux and real engines).
#[derive(Debug, Clone, PartialEq)]
pub enum ContentWire {
    /// Plain text content.
    Text(String),
    /// Block content.
    Blocks(Vec<BlockWire>),
}

/// One content block.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockWire {
    /// Text block.
    Text(String),
    /// Thinking block.
    Thinking(String),
    /// Tool call. `arguments` is kept raw.
    ToolCall {
        /// Call id.
        id: String,
        /// Tool name.
        name: String,
        /// Arguments, raw.
        arguments: Value,
    },
    /// Image or any other block, kept raw.
    Other(Value),
}

/// A decoded agent message.
#[derive(Debug, Clone, PartialEq)]
pub struct MessageWire {
    /// Message role.
    pub role: Role,
    /// Message content.
    pub content: ContentWire,
    /// Timestamp in epoch milliseconds, when present.
    pub timestamp: Option<i64>,
    /// Stop reason of an assistant message (`stop`, `length`, `toolUse`, `error`, `aborted`).
    pub stop_reason: Option<String>,
    /// Error message of a failed assistant message.
    pub error_message: Option<String>,
    /// Custom type of a custom message.
    pub custom_type: Option<String>,
    /// Whether a custom message is shown. Defaults to `true` when absent.
    pub display: bool,
    /// Details object, raw.
    pub details: Option<Value>,
    /// `toolCallId` of a tool result.
    pub tool_call_id: Option<String>,
    /// `toolName` of a tool result.
    pub tool_name: Option<String>,
    /// Whether a tool result is an error.
    pub is_error: bool,
    /// `summary` of a compaction or branch summary.
    pub summary: Option<String>,
    /// `tokensBefore` of a compaction summary.
    pub tokens_before: Option<u64>,
    /// `command` of a user bash execution.
    pub command: Option<String>,
    /// `output` of a user bash execution.
    pub output: Option<String>,
    /// `exitCode` of a user bash execution.
    pub exit_code: Option<i64>,
    /// Whether a user bash execution was cancelled.
    pub cancelled: bool,
}

/// Decodes one message. Fails only when the role is missing or the value is not an object.
///
/// # Errors
///
/// Returns [`WireError::Malformed`] when the value is not an object or has no string `role`.
pub fn decode_message(v: &Value) -> Result<MessageWire, WireError> {
    let obj = v
        .as_object()
        .ok_or_else(|| WireError::Malformed { what: "message", reason: "not an object".into() })?;
    let role = obj
        .get("role")
        .and_then(Value::as_str)
        .ok_or_else(|| WireError::Malformed { what: "message", reason: "missing role".into() })?;
    let content = match obj.get("content") {
        Some(Value::String(s)) => ContentWire::Text(s.clone()),
        Some(Value::Array(items)) => ContentWire::Blocks(items.iter().map(decode_block).collect()),
        _ => ContentWire::Text(String::new()),
    };
    Ok(MessageWire {
        role: Role::from_wire(role),
        content,
        timestamp: obj.get("timestamp").and_then(Value::as_i64),
        stop_reason: obj.get("stopReason").and_then(Value::as_str).map(str::to_owned),
        error_message: obj.get("errorMessage").and_then(Value::as_str).map(str::to_owned),
        custom_type: obj.get("customType").and_then(Value::as_str).map(str::to_owned),
        display: obj.get("display").and_then(Value::as_bool).unwrap_or(true),
        details: obj.get("details").cloned(),
        tool_call_id: text_field(obj, "toolCallId"),
        tool_name: text_field(obj, "toolName"),
        is_error: obj.get("isError").and_then(Value::as_bool).unwrap_or(false),
        summary: text_field(obj, "summary"),
        tokens_before: obj.get("tokensBefore").and_then(Value::as_u64),
        command: text_field(obj, "command"),
        output: text_field(obj, "output"),
        exit_code: obj.get("exitCode").and_then(Value::as_i64),
        cancelled: obj.get("cancelled").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn text_field(obj: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Decodes a list of messages, one result per message, so a single bad message does not hide the others.
#[must_use]
pub fn decode_messages(values: &[Value]) -> Vec<Result<MessageWire, WireError>> {
    values.iter().map(decode_message).collect()
}

fn decode_block(b: &Value) -> BlockWire {
    let text = || b.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
    match b.get("type").and_then(Value::as_str) {
        Some("text") => BlockWire::Text(text()),
        Some("thinking") => {
            BlockWire::Thinking(b.get("thinking").and_then(Value::as_str).unwrap_or_default().to_owned())
        }
        Some("toolCall") => BlockWire::ToolCall {
            id: b.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(),
            name: b.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
            arguments: b.get("arguments").cloned().unwrap_or(Value::Null),
        },
        _ => BlockWire::Other(b.clone()),
    }
}
