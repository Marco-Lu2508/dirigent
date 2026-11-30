// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds one active-branch entry of a pi-format session into the summary and the transcript. Ported from Codeg's
//! `parse_message_record` (`parsers/pi.rs` 1011-1119), `parse_bash_execution` (1256-1319) and `parse_compaction`
//! (1144-1197). Entries of other kinds (`session`, `session_info`, `usage`, `thinking_level_change`, `label`,
//! `custom`, unknown) contribute nothing here; `session_info` is read by `mod.rs` as the title.

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, StopReason, ToolCall, ToolCallId, ToolCallStatus,
    ToolCallUpdate, ToolContent, TranscriptItem,
};
use serde_json::{Value, json};

use super::content::{self, AssistantBlock};
use super::tools;
use super::tree::entry_id;
use super::{Acc, non_empty_str};
use crate::meta::TokenUsage;
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

/// Folds the entry at `index` (its position in the file, used for ids that the entry lacks).
pub(super) fn fold_entry(acc: &mut Acc, index: usize, value: &Value) {
    match value.get("type").and_then(Value::as_str) {
        Some("model_change") => {
            if let Some(model) = non_empty_str(value, "modelId") {
                acc.note_model(&model);
            }
        }
        Some("message") => {
            if let Some(message) = value.get("message") {
                fold_message(acc, &record_id(index, value), message);
            }
        }
        Some("bashExecution") => fold_bash(acc, &record_id(index, value), value),
        Some("compaction") => acc.emit(|| {
            SessionEventKind::ItemAdded(TranscriptItem::Notice {
                level: NoticeLevel::Info,
                text: "Context compacted".to_owned(),
            })
        }),
        _ => {}
    }
}

/// The entry's own id, or a position-based id for an entry without one.
fn record_id(index: usize, value: &Value) -> String {
    entry_id(value).map_or_else(|| format!("pi-{index}"), str::to_owned)
}

fn fold_message(acc: &mut Acc, id: &str, message: &Value) {
    match message.get("role").and_then(Value::as_str) {
        Some("user") => fold_user(acc, id, message),
        Some("assistant") => fold_assistant(acc, id, message),
        Some("toolResult") => fold_tool_result(acc, message),
        _ => {}
    }
}

fn fold_user(acc: &mut Acc, id: &str, message: &Value) {
    let text = content::user_text(message.get("content"));
    if text.trim().is_empty() {
        return;
    }
    if acc.first_prompt.is_none() {
        acc.first_prompt = Some(text.clone());
    }
    acc.message_count += 1;
    let id = MessageId::new(id);
    acc.emit(move || {
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
    });
}

/// One assistant message: its thoughts, its text (joined, one item), its tool calls, then its stop reason and
/// usage. pi writes one message per response, so the message id stands for the response.
fn fold_assistant(acc: &mut Acc, id: &str, message: &Value) {
    if let Some(model) = non_empty_str(message, "model") {
        acc.note_model(&model);
    }
    let mut texts: Vec<String> = Vec::new();
    let mut calls: Vec<(String, String, Value)> = Vec::new();
    for block in content::assistant_blocks(message.get("content")) {
        match block {
            AssistantBlock::Thinking(text) => {
                let thought = MessageId::new(format!("{id}#thought"));
                acc.emit(move || SessionEventKind::ThoughtChunk { id: thought, text });
            }
            AssistantBlock::Text(text) => texts.push(text),
            AssistantBlock::ToolCall { id, name, arguments } => calls.push((id, name, arguments)),
        }
    }
    let text = texts.join("\n\n");
    if !text.is_empty() {
        acc.message_count += 1;
        let text_id = MessageId::new(format!("{id}#text"));
        acc.emit(move || SessionEventKind::AgentMessageChunk { id: text_id, text });
    }
    for (call_id, name, arguments) in calls {
        fold_tool_call(acc, call_id, &name, arguments);
    }
    fold_stop(acc, message);
    if let Some(usage) = usage_of(message.get("usage")) {
        acc.claim_usage(id, usage);
    }
}

/// pi's `stopReason`: `error` is shown as a notice (its content is usually empty), `aborted` ends the turn as
/// cancelled, `stop` and `length` end it as in the agent's own stop reasons, and `toolUse` ends nothing.
fn fold_stop(acc: &mut Acc, message: &Value) {
    match message.get("stopReason").and_then(Value::as_str) {
        Some("error") => {
            let text = non_empty_str(message, "errorMessage")
                .unwrap_or_else(|| "The model provider reported an error.".to_owned());
            acc.emit(move || {
                SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Error, text })
            });
        }
        Some(reason) => {
            let stop = match reason {
                "stop" => StopReason::EndTurn,
                "length" => StopReason::MaxTokens,
                "aborted" => StopReason::Cancelled,
                _ => return,
            };
            acc.emit(move || SessionEventKind::TurnEnded { stop_reason: stop });
        }
        None => {}
    }
}

fn fold_tool_call(acc: &mut Acc, call_id: String, name: &str, arguments: Value) {
    let title = tools::title_of(name, &arguments);
    let kind = tools::kind_of(name);
    let locations = tools::locations_of(name, &arguments);
    acc.emit(move || {
        SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new(call_id),
            title,
            kind,
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations,
            raw_input: Some(arguments),
        }))
    });
}

/// A tool result completes its call; its text is the output pi displays, truncated.
fn fold_tool_result(acc: &mut Acc, message: &Value) {
    let Some(call_id) = non_empty_str(message, "toolCallId") else { return };
    let failed = message.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let content = message.get("content").and_then(content::tool_result_text).map_or_else(Vec::new, |text| {
        vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]
    });
    let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
    acc.emit(move || {
        SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            status: Some(status),
            content: Some(content),
            ..ToolCallUpdate::new(call_id)
        })
    });
}

/// A `bashExecution` (a `!` command the user ran) becomes an Execute tool call with its output. It fails when it
/// was cancelled, when its exit code is non-zero, or when it has no exit code at all (an interrupted run).
fn fold_bash(acc: &mut Acc, id: &str, value: &Value) {
    let command = value.get("command").and_then(Value::as_str).unwrap_or_default().to_owned();
    let cancelled = value.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
    let exit_code = value.get("exitCode").and_then(Value::as_i64);
    let failed = cancelled || exit_code != Some(0);
    let mut output = value.get("output").and_then(Value::as_str).unwrap_or_default().to_owned();
    if cancelled {
        append_line(&mut output, "[cancelled]");
    }
    if value.get("truncated").and_then(Value::as_bool).unwrap_or(false) {
        let notice = match non_empty_str(value, "fullOutputPath") {
            Some(path) => format!("[output truncated by pi; full output: {path}]"),
            None => "[output truncated by pi]".to_owned(),
        };
        append_line(&mut output, &notice);
    }
    let call_id = format!("bash-{id}");
    let input = json!({ "command": command });
    let title = tools::title_of("bash", &input);
    acc.emit(|| {
        SessionEventKind::ItemAdded(TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new(call_id.clone()),
            title,
            kind: tools::kind_of("bash"),
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: Some(input),
        }))
    });
    let status = if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
    let content = if output.is_empty() {
        Vec::new()
    } else {
        vec![ToolContent::Text { text: truncate_chars(&output, TOOL_OUTPUT_MAX_CHARS) }]
    };
    acc.emit(move || {
        SessionEventKind::ToolCallUpdated(ToolCallUpdate {
            status: Some(status),
            content: Some(content),
            ..ToolCallUpdate::new(call_id)
        })
    });
}

fn append_line(text: &mut String, line: &str) {
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(line);
}

/// pi's `usage` object (`input`, `output`, `cacheRead`, `cacheWrite`); `None` when all four are zero or absent.
pub(super) fn usage_of(usage: Option<&Value>) -> Option<TokenUsage> {
    let usage = usage?;
    let field = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let found = TokenUsage {
        input_tokens: field("input"),
        output_tokens: field("output"),
        cache_read_tokens: field("cacheRead"),
        cache_write_tokens: field("cacheWrite"),
    };
    (found.total() > 0).then_some(found)
}
