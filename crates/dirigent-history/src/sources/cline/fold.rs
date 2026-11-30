// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Cline messages into a summary and a transcript in one pass. Ported from Codeg's `ClineParser` transcript and
//! summary builders (`src-tauri/src/parsers/cline.rs`, lines 515-672 and 797-871), reduced to what Dirigent's
//! transcript model shows. Each message is one transcript unit: its text is one agent message, its thinking one
//! thought, its tool uses tool calls, and the tool results of a user message update their calls.

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolContent, ToolKind, ToolLocation, Transcript, TranscriptItem,
};
use serde_json::Value;

use super::records::{self, Msg, Visibility};
use crate::meta::{TokenUsage, push_unique_model};
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

/// The summary and transcript of one pass over a conversation.
#[derive(Debug, Default)]
pub(super) struct Folded {
    pub(super) transcript: Transcript,
    pub(super) first_prompt: Option<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) models: Vec<String>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
    collect: bool,
}

/// Folds `messages` (each with its index in the file, which keys its item ids). With `collect == false` only the
/// summary is built. Hidden messages (hook context, status lines, display-only records) contribute nothing.
pub(super) fn fold(messages: &[(usize, Msg)], collect: bool) -> Folded {
    let mut out = Folded { collect, ..Folded::default() };
    for (index, msg) in messages {
        out.note_time(msg.ts);
        match &msg.visibility {
            Visibility::Hidden => {}
            Visibility::Compaction => out.emit(&SessionEventKind::ItemAdded(TranscriptItem::Notice {
                level: NoticeLevel::Info,
                text: "Context compacted".to_owned(),
            })),
            Visibility::Error(text) => {
                let text = text.trim();
                if !text.is_empty() {
                    let text = text.to_owned();
                    out.emit(&SessionEventKind::ItemAdded(TranscriptItem::Notice {
                        level: NoticeLevel::Error,
                        text,
                    }));
                }
            }
            Visibility::Shown => match msg.role.as_str() {
                "user" => fold_user(&mut out, *index, msg),
                "assistant" => fold_assistant(&mut out, *index, msg),
                _ => {}
            },
        }
    }
    out
}

impl Folded {
    fn emit(&mut self, kind: &SessionEventKind) {
        if self.collect {
            self.transcript.apply(kind);
        }
    }

    fn note_time(&mut self, ts: Option<i64>) {
        if let Some(ms) = ts {
            self.first_ms = Some(self.first_ms.map_or(ms, |first| first.min(ms)));
            self.last_ms = Some(self.last_ms.map_or(ms, |last| last.max(ms)));
        }
    }
}

/// A user message: tool results update their calls, and what the user typed becomes a user message.
fn fold_user(out: &mut Folded, index: usize, msg: &Msg) {
    let results = tool_results(&msg.content);
    let has_results = !results.is_empty();
    for (id, failed, output) in results {
        let mut update = ToolCallUpdate::new(ToolCallId::new(id));
        update.status = Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed });
        let output = truncate_chars(&output, TOOL_OUTPUT_MAX_CHARS);
        if !output.is_empty() {
            update.content = Some(vec![ToolContent::Text { text: output }]);
        }
        out.emit(&SessionEventKind::ToolCallUpdated(update));
    }
    let text = records::text_of(&msg.content);
    let Some(prompt) = records::user_prompt(&text, !has_results) else { return };
    if out.first_prompt.is_none() {
        out.first_prompt = Some(prompt.clone());
    }
    out.message_count = out.message_count.saturating_add(1);
    let id = MessageId::new(format!("user-{index}"));
    out.emit(&SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
        id,
        text: prompt,
        attachments: Vec::new(),
    }));
}

/// `(tool call id, failed, output text)` of every `tool_result` block of a user message.
fn tool_results(content: &Value) -> Vec<(String, bool, String)> {
    let Some(blocks) = content.as_array() else { return Vec::new() };
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
        .filter_map(|block| {
            let id = block.get("tool_use_id").and_then(Value::as_str).filter(|id| !id.is_empty())?;
            let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
            Some((id.to_owned(), failed, output_text(block.get("content"))))
        })
        .collect()
}

/// A tool result's payload: a string, or an array of blocks whose text is joined by newlines.
fn output_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// An assistant message: thinking, text and tool uses in the order they were written. Its usage is counted once.
fn fold_assistant(out: &mut Folded, index: usize, msg: &Msg) {
    if let Some(model) = &msg.model {
        push_unique_model(&mut out.models, model);
    }
    if let Some(usage) = &msg.usage {
        out.usage.add(usage);
    }
    let blocks: Vec<Value> = match &msg.content {
        Value::String(text) => vec![serde_json::json!({ "type": "text", "text": text })],
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let mut has_text = false;
    for (position, block) in blocks.iter().enumerate() {
        match block.get("type").and_then(Value::as_str) {
            Some("thinking") => {
                let text = block.get("thinking").and_then(Value::as_str).unwrap_or_default();
                if !text.trim().is_empty() {
                    let id = MessageId::new(format!("msg-{index}#thought"));
                    out.emit(&SessionEventKind::ThoughtChunk { id, text: text.to_owned() });
                }
            }
            Some("text") => {
                let text = block.get("text").and_then(Value::as_str).unwrap_or_default();
                if text.trim().is_empty() {
                    continue;
                }
                let chunk = if has_text { format!("\n\n{text}") } else { text.to_owned() };
                has_text = true;
                let id = MessageId::new(format!("msg-{index}"));
                out.emit(&SessionEventKind::AgentMessageChunk { id, text: chunk });
            }
            Some("tool_use") => fold_tool_use(out, index, position, block),
            _ => {}
        }
    }
    if has_text {
        out.message_count = out.message_count.saturating_add(1);
    }
}

/// A tool use as a pending tool call. Its id is the one Cline wrote, or one made from the message position.
fn fold_tool_use(out: &mut Folded, index: usize, position: usize, block: &Value) {
    let id = block
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map_or_else(|| format!("msg-{index}#tool-{position}"), str::to_owned);
    let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
    let input = block.get("input").cloned().unwrap_or(Value::Null);
    let path = records::str_field_at(&input, "/path");
    let title = match &path {
        Some(path) => format!("{name} {path}"),
        None => name.to_owned(),
    };
    let locations = path.iter().map(|path| ToolLocation { path: path.clone(), line: None }).collect();
    let call = ToolCall {
        id: ToolCallId::new(id),
        title,
        kind: kind_of(name),
        status: ToolCallStatus::Pending,
        content: Vec::new(),
        locations,
        raw_input: Some(input),
    };
    out.emit(&SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
}

/// The kind of a Cline tool, by its name. Unknown names are `Other`.
fn kind_of(name: &str) -> ToolKind {
    match name {
        "read_file" => ToolKind::Read,
        "list_files" | "search_files" => ToolKind::Search,
        "write_to_file" | "replace_in_file" => ToolKind::Edit,
        "execute_command" => ToolKind::Execute,
        "web_fetch" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}
