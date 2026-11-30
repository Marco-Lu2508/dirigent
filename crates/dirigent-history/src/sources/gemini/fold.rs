// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Gemini CLI messages into a summary and a transcript in one pass. Ported from Codeg's
//! `parse_summary_from_value`, `parse_user_blocks`, `parse_assistant_blocks`, `parse_usage` and
//! `parse_conversation_detail` (`src-tauri/src/parsers/gemini.rs`, lines 536-560, 597-645, 646-759, 822-941 and
//! 942-1098), reduced to what Dirigent's transcript model shows. Thoughts of one reply are joined into one thought.

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolContent, Transcript, TranscriptItem,
};
use serde_json::{Map, Value};

use super::tools;
use crate::meta::{TokenUsage, push_unique_model};
use crate::text::{title_from_text, truncate_chars};
use crate::timestamp::value_ms;

/// The summary and transcript of one chat.
#[derive(Debug, Default)]
pub(super) struct Folded {
    pub(super) transcript: Transcript,
    pub(super) title: Option<String>,
    pub(super) models: Vec<String>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    /// The first workspace directory gemini recorded in `$set.directories`.
    pub(super) directory: Option<String>,
}

/// Folds the metadata and messages of a chat. With `collect == false` the transcript is not built.
pub(super) fn fold(metadata: &Map<String, Value>, messages: &[Value], collect: bool) -> Folded {
    let mut out = Folded { directory: first_directory(metadata), ..Folded::default() };
    let mut prompt_title = None;
    let mut topic_title = None;
    for (index, message) in messages.iter().enumerate() {
        if let Some(ms) = message.get("timestamp").and_then(value_ms) {
            out.first_ms = Some(out.first_ms.map_or(ms, |first| first.min(ms)));
            out.last_ms = Some(out.last_ms.map_or(ms, |last| last.max(ms)));
        }
        let id =
            message.get("id").and_then(Value::as_str).map_or_else(|| format!("msg-{index}"), str::to_owned);
        match message.get("type").and_then(Value::as_str).unwrap_or_default() {
            "user" => {
                if let Some(text) = user_text(message) {
                    if prompt_title.is_none() && !text.trim_start().starts_with("<session_context") {
                        prompt_title = title_from_text(&text);
                    }
                    out.message_count += 1;
                    emit(&mut out, collect, || {
                        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                            id: MessageId::new(id),
                            text,
                            attachments: Vec::new(),
                        })
                    });
                }
            }
            "gemini" | "assistant" | "model" => {
                if let Some(model) = message.get("model").and_then(Value::as_str) {
                    push_unique_model(&mut out.models, model);
                }
                out.usage.add(&usage_of(message));
                let replied = reply(&mut out, message, &id, collect);
                out.message_count += u32::from(replied);
                topic_title = update_topic(message).or(topic_title);
            }
            "info" => notice(&mut out, collect, NoticeLevel::Info, message),
            "error" => notice(&mut out, collect, NoticeLevel::Error, message),
            _ => {}
        }
    }
    out.title = summary_title(metadata).or(topic_title).or(prompt_title);
    out
}

/// Applies an event to the transcript when collecting; the closure does not run otherwise.
fn emit(out: &mut Folded, collect: bool, make: impl FnOnce() -> SessionEventKind) {
    if collect {
        out.transcript.apply(&make());
    }
}

/// The text of a user message: a string, or the text parts of a list (images are not shown).
fn user_text(message: &Value) -> Option<String> {
    let text = match message.get("content")? {
        Value::String(text) => text.trim().to_owned(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    };
    (!text.is_empty()).then_some(text)
}

/// Emits one reply: its thoughts, its text, then its tool calls in order. Returns whether it showed any text.
fn reply(out: &mut Folded, message: &Value, id: &str, collect: bool) -> bool {
    let thoughts: Vec<String> = message
        .get("thoughts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(thought_text)
        .collect();
    if !thoughts.is_empty() {
        let text = thoughts.join("\n\n");
        let thought_id = format!("{id}#thought");
        emit(out, collect, || SessionEventKind::ThoughtChunk { id: MessageId::new(thought_id), text });
    }
    let text = message.get("content").and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
    if let Some(text) = text {
        let text_id = format!("{id}#text");
        let text = text.to_owned();
        emit(out, collect, || SessionEventKind::AgentMessageChunk { id: MessageId::new(text_id), text });
    }
    if let Some(calls) = message.get("toolCalls").and_then(Value::as_array) {
        for (index, call) in calls.iter().enumerate() {
            tool_call(out, call, &format!("{id}#call{index}"), collect);
        }
    }
    text.is_some()
}

/// One thought as `subject: description`, either part alone when the other is blank.
fn thought_text(thought: &Value) -> Option<String> {
    let part = |key: &str| thought.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    match (part("subject"), part("description")) {
        (Some(subject), Some(description)) => Some(format!("{subject}: {description}")),
        (Some(text), None) | (None, Some(text)) => Some(text.to_owned()),
        (None, None) => None,
    }
}

/// A tool call: a plan update for `write_todos`, otherwise a tool call item followed by its result.
fn tool_call(out: &mut Folded, call: &Value, fallback_id: &str, collect: bool) {
    let name = call.get("name").and_then(Value::as_str).unwrap_or("unknown");
    let args = call.get("args").cloned().unwrap_or(Value::Null);
    if name == tools::TODO_TOOL {
        if let Some(entries) = tools::plan_entries(&args) {
            emit(out, collect, || SessionEventKind::PlanUpdated { entries });
        }
        return;
    }
    let id = ToolCallId::new(call.get("id").and_then(Value::as_str).unwrap_or(fallback_id));
    let item = ToolCall {
        id: id.clone(),
        title: tools::title_of(call, name, &args),
        kind: tools::kind_of(name),
        status: ToolCallStatus::Pending,
        content: Vec::new(),
        locations: tools::locations_of(&args),
        raw_input: Some(args),
    };
    emit(out, collect, || SessionEventKind::ItemAdded(TranscriptItem::ToolCall(item)));
    let mut update = ToolCallUpdate::new(id);
    update.status =
        Some(if tools::failed(call) { ToolCallStatus::Failed } else { ToolCallStatus::Completed });
    update.content = tools::output_text(call).map(|text| vec![ToolContent::Text { text }]);
    emit(out, collect, || SessionEventKind::ToolCallUpdated(update));
}

fn notice(out: &mut Folded, collect: bool, level: NoticeLevel, message: &Value) {
    let Some(text) = message.get("content").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty())
    else {
        return;
    };
    let text = text.to_owned();
    emit(out, collect, || SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text }));
}

/// The usage of one reply, in Dirigent's disjoint buckets (Codeg `parse_usage`): gemini's `input` already includes
/// the cached tokens, its `output` excludes thoughts and tool prompts, and a reply with no generated side uses
/// `total - input`.
fn usage_of(message: &Value) -> TokenUsage {
    let Some(tokens) = message.get("tokens") else { return TokenUsage::default() };
    let field = |key: &str| tokens.get(key).and_then(Value::as_u64);
    let input = field("input").unwrap_or(0);
    let cached = field("cached").unwrap_or(0);
    let output_tokens = match (field("output"), field("thoughts"), field("tool")) {
        (None, None, None) => field("total").unwrap_or(0).saturating_sub(input),
        (output, thoughts, tool) => {
            output.unwrap_or(0).saturating_add(thoughts.unwrap_or(0)).saturating_add(tool.unwrap_or(0))
        }
    };
    TokenUsage {
        input_tokens: input.saturating_sub(cached),
        output_tokens,
        cache_read_tokens: cached,
        cache_write_tokens: 0,
    }
}

/// gemini's own summary (`$set.summary`), capped at 100 characters.
fn summary_title(metadata: &Map<String, Value>) -> Option<String> {
    let text = metadata.get("summary").and_then(Value::as_str)?.trim();
    (!text.is_empty()).then(|| truncate_chars(text, 100))
}

/// The title of the last `update_topic` call of a reply.
fn update_topic(message: &Value) -> Option<String> {
    message
        .get("toolCalls")
        .and_then(Value::as_array)?
        .iter()
        .rev()
        .find(|call| call.get("name").and_then(Value::as_str) == Some("update_topic"))
        .and_then(|call| tools::topic_title(call.get("args")?))
}

fn first_directory(metadata: &Map<String, Value>) -> Option<String> {
    metadata
        .get("directories")
        .and_then(Value::as_array)?
        .first()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}
