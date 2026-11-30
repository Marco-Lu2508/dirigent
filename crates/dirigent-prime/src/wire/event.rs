//! Session events (`session_event.event`). Only the events Dirigent maps are typed. Everything else, including
//! malformed input, becomes `Other` with its kind, so new Prime events never break parsing.

use serde_json::Value;

use super::message::{MessageWire, decode_message};
use super::payload::{CompactionEndWire, GoalWire, RefinementResultWire};

/// One session event, decoded by its `type`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum EventWire {
    /// `agent_start`: a run started.
    AgentStart,
    /// `agent_end`: a run ended.
    AgentEnd {
        /// Whether the run was aborted.
        aborted: bool,
    },
    /// `turn_start`.
    TurnStart,
    /// `turn_end`.
    TurnEnd,
    /// `message_start`, carrying the message as sent.
    MessageStart(MessageWire),
    /// `message_update`, carrying the full partial message and, for real engines, the delta.
    MessageUpdate {
        /// The full partial message.
        message: MessageWire,
        /// The delta, when the engine sent one.
        delta: Option<DeltaWire>,
    },
    /// `message_end`.
    MessageEnd(MessageWire),
    /// `tool_execution_start`.
    ToolExecutionStart {
        /// Tool call id.
        tool_call_id: String,
        /// Tool name.
        tool_name: String,
        /// Arguments the model passed, raw (`null` when absent).
        args: Value,
    },
    /// `tool_execution_update`.
    ToolExecutionUpdate {
        /// Tool call id.
        tool_call_id: String,
        /// Partial result so far, raw (`null` when absent).
        partial_result: Value,
    },
    /// `tool_execution_end`.
    ToolExecutionEnd {
        /// Tool call id.
        tool_call_id: String,
        /// Whether the tool failed.
        is_error: bool,
        /// The result, raw (`null` when absent).
        result: Value,
    },
    /// `bash_start` of a user bash command.
    BashStart {
        /// Run id.
        run_id: String,
        /// The command line, when the daemon reports it.
        command: Option<String>,
    },
    /// `bash_output` chunk.
    BashOutput {
        /// Output text.
        chunk: String,
    },
    /// `bash_end`.
    BashEnd {
        /// Run id.
        run_id: String,
        /// Exit code, if the process exited.
        exit_code: Option<i64>,
        /// Whether the command was cancelled.
        cancelled: bool,
    },
    /// `auto_retry_start`.
    AutoRetryStart {
        /// Attempt number.
        attempt: u64,
        /// Maximum attempts.
        max_attempts: u64,
        /// Delay before the retry, in milliseconds.
        delay_ms: u64,
    },
    /// `auto_retry_end`.
    AutoRetryEnd {
        /// Whether the retry succeeded.
        success: bool,
        /// Final error text when it failed.
        final_error: Option<String>,
    },
    /// `session_action_update`, with the action list kept raw.
    SessionActionUpdate(Value),
    /// `compaction_start`.
    CompactionStart {
        /// `manual`, `threshold` or `overflow`.
        reason: String,
    },
    /// `compaction_summary_delta`.
    CompactionSummaryDelta {
        /// Text delta.
        delta: String,
    },
    /// `compaction_end`.
    CompactionEnd(CompactionEndWire),
    /// `goal_update`.
    GoalUpdate(GoalWire),
    /// `rlm_child_update`, the child row as raw JSON (decoded by the mapper).
    RlmChildUpdate(Value),
    /// `refine_complete`.
    RefineComplete(RefinementResultWire),
    /// `refine_failed`.
    RefineFailed {
        /// Error text.
        error: String,
    },
    /// `thinking_level_changed`.
    ThinkingLevelChanged {
        /// The new level.
        level: String,
    },
    /// Any event Dirigent does not type, or one that failed to parse. `kind` is the wire type, or empty.
    Other {
        /// Wire type of the event, or empty when it had none.
        kind: String,
    },
}

/// The delta of a `message_update`: `text_*`, `thinking_*` or `toolcall_*` with its content index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaWire {
    /// The delta kind, such as `text_delta`.
    pub kind: String,
    /// Index of the content block the delta belongs to.
    pub content_index: u64,
    /// Text of the delta, when the kind carries text.
    pub text: Option<String>,
}

/// Decodes one `session_event.event` value. Never fails: unknown or malformed input becomes `Other`.
#[must_use]
pub fn parse_event(event: &Value) -> EventWire {
    let kind = event.get("type").and_then(Value::as_str).unwrap_or_default();
    let other = || EventWire::Other { kind: kind.to_owned() };
    match kind {
        "agent_start" => EventWire::AgentStart,
        "agent_end" => {
            EventWire::AgentEnd { aborted: event.get("aborted").and_then(Value::as_bool).unwrap_or(false) }
        }
        "turn_start" => EventWire::TurnStart,
        "turn_end" => EventWire::TurnEnd,
        "message_start" => decode_or(event, "message", other, EventWire::MessageStart),
        "message_end" => decode_or(event, "message", other, EventWire::MessageEnd),
        "message_update" => match event.get("message").map(decode_message) {
            Some(Ok(message)) => EventWire::MessageUpdate {
                message,
                delta: event.get("assistantMessageEvent").and_then(parse_delta),
            },
            _ => other(),
        },
        "tool_execution_start" => match str_field(event, "toolCallId") {
            Some(tool_call_id) => EventWire::ToolExecutionStart {
                tool_call_id,
                tool_name: str_field(event, "toolName").unwrap_or_default(),
                args: event.get("args").cloned().unwrap_or(Value::Null),
            },
            None => other(),
        },
        "tool_execution_update" => match str_field(event, "toolCallId") {
            Some(tool_call_id) => EventWire::ToolExecutionUpdate {
                tool_call_id,
                partial_result: event.get("partialResult").cloned().unwrap_or(Value::Null),
            },
            None => other(),
        },
        "bash_start" => EventWire::BashStart {
            run_id: str_field(event, "runId").unwrap_or_default(),
            command: str_field(event, "command"),
        },
        "bash_output" => EventWire::BashOutput { chunk: str_field(event, "chunk").unwrap_or_default() },
        "bash_end" => EventWire::BashEnd {
            run_id: str_field(event, "runId").unwrap_or_default(),
            exit_code: event.get("exitCode").and_then(Value::as_i64),
            cancelled: event.get("cancelled").and_then(Value::as_bool).unwrap_or(false),
        },
        "auto_retry_start" => EventWire::AutoRetryStart {
            attempt: event.get("attempt").and_then(Value::as_u64).unwrap_or(0),
            max_attempts: event.get("maxAttempts").and_then(Value::as_u64).unwrap_or(0),
            delay_ms: event.get("delayMs").and_then(Value::as_u64).unwrap_or(0),
        },
        "auto_retry_end" => EventWire::AutoRetryEnd {
            success: event.get("success").and_then(Value::as_bool).unwrap_or(false),
            final_error: str_field(event, "finalError"),
        },
        "session_action_update" => EventWire::SessionActionUpdate(event.clone()),
        "tool_execution_end" => match str_field(event, "toolCallId") {
            Some(tool_call_id) => EventWire::ToolExecutionEnd {
                tool_call_id,
                is_error: event.get("isError").and_then(Value::as_bool).unwrap_or(false),
                result: event.get("result").cloned().unwrap_or(Value::Null),
            },
            None => other(),
        },
        "compaction_start" => {
            EventWire::CompactionStart { reason: str_field(event, "reason").unwrap_or_default() }
        }
        "compaction_summary_delta" => {
            EventWire::CompactionSummaryDelta { delta: str_field(event, "delta").unwrap_or_default() }
        }
        "compaction_end" => typed(event, other, EventWire::CompactionEnd),
        "goal_update" => {
            event.get("goal").map_or_else(other, |g| typed_value(g, other, EventWire::GoalUpdate))
        }
        "rlm_child_update" => event.get("child").map_or_else(other, |c| EventWire::RlmChildUpdate(c.clone())),
        "refine_complete" => {
            event.get("result").map_or_else(other, |r| typed_value(r, other, EventWire::RefineComplete))
        }
        "refine_failed" => match str_field(event, "error") {
            Some(error) => EventWire::RefineFailed { error },
            None => other(),
        },
        "thinking_level_changed" => match str_field(event, "level") {
            Some(level) => EventWire::ThinkingLevelChanged { level },
            None => other(),
        },
        _ => other(),
    }
}

/// Reads a string field, or `None` when it is absent or not a string.
fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Decodes `event[key]` as a message. A failure becomes `Other` with the event's kind.
fn decode_or(
    event: &Value,
    key: &str,
    other: impl Fn() -> EventWire,
    wrap: fn(MessageWire) -> EventWire,
) -> EventWire {
    match event.get(key).map(decode_message) {
        Some(Ok(m)) => wrap(m),
        _ => other(),
    }
}

/// Decodes the whole event value as `T`. A failure becomes `Other`.
fn typed<T: serde::de::DeserializeOwned>(
    event: &Value,
    other: impl Fn() -> EventWire,
    wrap: fn(T) -> EventWire,
) -> EventWire {
    typed_value(event, other, wrap)
}

/// Decodes `value` as `T`. A failure becomes `Other`.
fn typed_value<T: serde::de::DeserializeOwned>(
    value: &Value,
    other: impl Fn() -> EventWire,
    wrap: fn(T) -> EventWire,
) -> EventWire {
    serde_json::from_value::<T>(value.clone()).map_or_else(|_| other(), wrap)
}

/// Parses the `assistantMessageEvent` of a `message_update`. Returns `None` when it has no kind.
fn parse_delta(v: &Value) -> Option<DeltaWire> {
    let kind = v.get("type").and_then(Value::as_str)?.to_owned();
    let content_index = v.get("contentIndex").and_then(Value::as_u64).unwrap_or(0);
    let text = v.get("delta").and_then(Value::as_str).map(str::to_owned);
    Some(DeltaWire { kind, content_index, text })
}
