// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Grok's `updates.jsonl` ACP stream into a summary and a transcript, in one pass. Ported from Codeg's
//! `parse_updates` (`src-tauri/src/parsers/grok.rs`, lines 708-1117), reduced to what Dirigent's transcript model
//! shows. The vocabulary helpers live in `tools.rs`, the summary in `summary.rs`.
//!
//! Consecutive `agent_message_chunk` (or `agent_thought_chunk`) records of one turn join one item; any other record
//! closes the open message. Tool output is cumulative in Grok, so each update replaces the call's content.

use dirigent_types::{
    MessageId, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent,
    Transcript, TranscriptItem,
};
use serde_json::Value;

use super::tools;
use crate::meta::push_unique_model;
use crate::text::{TOOL_OUTPUT_MAX_CHARS, title_from_text, truncate_chars};
use crate::timestamp::value_ms;

/// The summary and transcript of one pass.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    pub(super) title: Option<String>,
    pub(super) models: Vec<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) message_count: u32,
}

/// The message a run of chunks is appending to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Message,
    Thought,
}

/// One pass over `updates.jsonl`. With `collect == false` only the summary is built.
#[derive(Debug)]
pub(super) struct Builder {
    collect: bool,
    out: Finished,
    open: Option<(Open, MessageId)>,
}

impl Builder {
    pub(super) fn new(collect: bool) -> Self {
        Self { collect, out: Finished::default(), open: None }
    }

    /// Takes in one notification. `index` is its position in the file and makes item ids unique.
    pub(super) fn feed(&mut self, index: u32, record: &Value) {
        let Some(update) = session_update(record) else { return };
        self.note_time(record.get("timestamp"));
        let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or_default();
        let chunk = match kind {
            "agent_message_chunk" => Some(Open::Message),
            "agent_thought_chunk" => Some(Open::Thought),
            _ => None,
        };
        if let Some(open) = chunk {
            self.chunk(index, open, update);
            return;
        }
        self.open = None;
        match kind {
            "user_message_chunk" => self.user(index, update),
            "tool_call" => self.tool_call(record, update),
            "tool_call_update" => self.tool_update(record, update),
            "turn_completed" => self.turn_end(update),
            // Background-task events repeat what the launch call and the polls already show.
            _ => {}
        }
    }

    /// Ends the pass.
    pub(super) fn finish(self) -> Finished {
        self.out
    }

    fn emit(&mut self, event: &SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(event);
        }
    }

    fn note_time(&mut self, timestamp: Option<&Value>) {
        let Some(ms) = timestamp.and_then(value_ms) else { return };
        self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
        self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
    }

    fn user(&mut self, index: u32, update: &Value) {
        let text = update.pointer("/content/text").and_then(Value::as_str).unwrap_or_default();
        if let Some(model) = update.get("_meta").and_then(|meta| meta.get("modelId")).and_then(Value::as_str)
        {
            push_unique_model(&mut self.out.models, model);
        }
        if text.trim().is_empty() {
            return;
        }
        if self.out.title.is_none() {
            self.out.title = title_from_text(text);
        }
        self.out.message_count = self.out.message_count.saturating_add(1);
        let id = MessageId::new(format!("grok-{index}"));
        self.emit(&SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id,
            text: text.to_owned(),
            attachments: Vec::new(),
        }));
    }

    fn chunk(&mut self, index: u32, open: Open, update: &Value) {
        let text = update.pointer("/content/text").and_then(Value::as_str).unwrap_or_default();
        if text.is_empty() {
            return;
        }
        let id = match &self.open {
            Some((known, id)) if *known == open => id.clone(),
            _ => {
                let id = MessageId::new(format!("grok-{index}"));
                if open == Open::Message {
                    self.out.message_count = self.out.message_count.saturating_add(1);
                }
                self.open = Some((open, id.clone()));
                id
            }
        };
        let event = match open {
            Open::Message => SessionEventKind::AgentMessageChunk { id, text: text.to_owned() },
            Open::Thought => SessionEventKind::ThoughtChunk { id, text: text.to_owned() },
        };
        self.emit(&event);
    }

    fn tool_call(&mut self, record: &Value, update: &Value) {
        let Some(id) = update.get("toolCallId").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            return;
        };
        let meta = update.get("_meta").and_then(|meta| meta.get("x.ai/tool"));
        let name = meta.and_then(|tool| tool.get("name")).and_then(Value::as_str);
        let kind = tools::kind_of(meta.and_then(|tool| tool.get("kind")).and_then(Value::as_str));
        let title = update
            .get("title")
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .or(name)
            .unwrap_or("Tool call")
            .to_owned();
        let raw_input = update.get("rawInput").cloned();
        let status = status_of_update(record, update).unwrap_or(ToolCallStatus::Pending);
        let call = ToolCall {
            id: ToolCallId::new(id),
            title,
            kind,
            status,
            content: Vec::new(),
            locations: tools::locations_of(raw_input.as_ref()),
            raw_input,
        };
        self.emit(&SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
    }

    fn tool_update(&mut self, record: &Value, update: &Value) {
        let Some(id) = update.get("toolCallId").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            return;
        };
        let mut changed = ToolCallUpdate::new(ToolCallId::new(id));
        changed.status = status_of_update(record, update);
        let text = tools::text_blocks(update.get("content"));
        if !text.is_empty() {
            changed.content =
                Some(vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]);
        }
        if changed.status.is_none() && changed.content.is_none() {
            return;
        }
        self.emit(&SessionEventKind::ToolCallUpdated(changed));
    }

    fn turn_end(&mut self, update: &Value) {
        let reason = tools::stop_reason_of(update.get("stop_reason").and_then(Value::as_str));
        self.emit(&SessionEventKind::TurnEnded { stop_reason: reason });
    }
}

/// The `update` object of a `session/update` or `_x.ai/session/update` notification.
fn session_update(record: &Value) -> Option<&Value> {
    match record.get("method").and_then(Value::as_str)? {
        "session/update" | "_x.ai/session/update" => record.get("params")?.get("update"),
        _ => None,
    }
}

/// A call's status: the inner `update.status` when present, else the line-level `updateParams.status`.
fn status_of_update(record: &Value, update: &Value) -> Option<ToolCallStatus> {
    update.get("status").and_then(Value::as_str).and_then(tools::status_of).or_else(|| {
        record.pointer("/params/_meta/updateParams/status").and_then(Value::as_str).and_then(tools::status_of)
    })
}
