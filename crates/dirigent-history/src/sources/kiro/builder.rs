// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Kiro's event-log records into a transcript and a message count, in one pass. Ported from Codeg's
//! `parse_transcript` (`src-tauri/src/parsers/kiro.rs`, lines 734-859) and its content blocks (280-484), reduced to
//! the transcript model. Records are read in file order; a record whose `message_id` was seen before is skipped.

use std::collections::{HashMap, HashSet};

use dirigent_types::{
    MessageId, NoticeLevel, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate,
    ToolContent, ToolKind, Transcript, TranscriptItem,
};
use serde_json::Value;

use super::tools;
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};
use crate::timestamp::value_ms;

/// The fold of one event log.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    /// Text of the first prompt, for a title when the metadata has none.
    pub(super) first_prompt: Option<String>,
    /// Oldest and newest prompt times, milliseconds since the epoch.
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    /// User messages and agent text items, as the transcript counts them.
    pub(super) message_count: u32,
}

/// One pass over a log. With `collect == false` only the counts and times are kept.
#[derive(Debug)]
pub(super) struct Builder {
    collect: bool,
    out: Finished,
    seen: HashSet<String>,
    /// Kind of each tool call by id, so a result can tell a successful edit (which keeps its diff) apart.
    tool_kinds: HashMap<String, ToolKind>,
    synthetic: u32,
}

impl Builder {
    pub(super) fn new(collect: bool) -> Self {
        Self {
            collect,
            out: Finished::default(),
            seen: HashSet::new(),
            tool_kinds: HashMap::new(),
            synthetic: 0,
        }
    }

    /// Takes in one record. Unknown kinds and malformed records are ignored.
    pub(super) fn feed(&mut self, record: &Value) {
        let Some(data) = record.get("data") else { return };
        let kind = record.get("kind").and_then(Value::as_str).unwrap_or_default();
        let message_id = str_of(data, "message_id").map(str::to_owned);
        if let Some(id) = &message_id
            && !self.seen.insert(id.clone())
        {
            return;
        }
        match kind {
            "Prompt" | "CancelledPrompt" => self.prompt(data, message_id),
            "AssistantMessage" => self.assistant(data, message_id),
            "ToolResults" => self.tool_results(data),
            "Compaction" => self.emit(|| {
                SessionEventKind::ItemAdded(TranscriptItem::Notice {
                    level: NoticeLevel::Info,
                    text: "Context compacted".to_owned(),
                })
            }),
            "Clear" => self.user_text(message_id, "/clear".to_owned()),
            // `ResetTo` (a rewind forks into a new session) and kinds a later release adds are not shown.
            _ => {}
        }
    }

    /// Ends the pass.
    pub(super) fn finish(self) -> Finished {
        self.out
    }

    /// Applies an event when collecting; the closure is not run otherwise.
    fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(&make());
        }
    }

    /// A fresh id for a record without one.
    fn fresh_id(&mut self, prefix: &str) -> String {
        self.synthetic += 1;
        format!("{prefix}-{}", self.synthetic)
    }

    fn prompt(&mut self, data: &Value, message_id: Option<String>) {
        if let Some(ms) = data.pointer("/meta/timestamp").and_then(value_ms) {
            self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
            self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
        }
        let text = prompt_text(data);
        if text.is_empty() {
            return;
        }
        if self.out.first_prompt.is_none() {
            self.out.first_prompt = Some(text.clone());
        }
        self.user_text(message_id, text);
    }

    /// One user message; the count and the item stay in step.
    fn user_text(&mut self, message_id: Option<String>, text: String) {
        let id = message_id.unwrap_or_else(|| self.fresh_id("kiro-user"));
        self.out.message_count += 1;
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
                id: MessageId::new(id),
                text,
                attachments: Vec::new(),
            })
        });
    }

    /// An `AssistantMessage`: text and thinking become chunks, tool uses become pending tool calls. Each run of
    /// one kind between tool calls is its own item, `<response-id>#<n>`.
    fn assistant(&mut self, data: &Value, message_id: Option<String>) {
        let response = message_id.unwrap_or_else(|| self.fresh_id("kiro-response"));
        let mut run = 0u32;
        let mut previous: Option<&str> = None;
        for block in blocks(data) {
            match block.get("kind").and_then(Value::as_str) {
                Some("thinking") => {
                    let Some(text) = str_of(block.get("data").unwrap_or(&Value::Null), "text") else {
                        continue;
                    };
                    if previous != Some("thought") {
                        run += 1;
                        previous = Some("thought");
                    }
                    let id = MessageId::new(format!("{response}#{run}"));
                    let text = text.to_owned();
                    self.emit(move || SessionEventKind::ThoughtChunk { id, text });
                }
                Some("text") => {
                    let Some(text) =
                        block.get("data").and_then(Value::as_str).filter(|t| !t.trim().is_empty())
                    else {
                        continue;
                    };
                    let mut chunk = text.to_owned();
                    if previous == Some("text") {
                        chunk.insert_str(0, "\n\n");
                    } else {
                        run += 1;
                        previous = Some("text");
                        self.out.message_count += 1;
                    }
                    let id = MessageId::new(format!("{response}#{run}"));
                    self.emit(move || SessionEventKind::AgentMessageChunk { id, text: chunk });
                }
                Some("toolUse") => {
                    run += 1;
                    previous = Some("tool");
                    self.tool_use(block.get("data"), &response);
                }
                _ => {}
            }
        }
    }

    fn tool_use(&mut self, body: Option<&Value>, response: &str) {
        let Some(body) = body else { return };
        let Some(name) = str_of(body, "name") else { return };
        let input = body.get("input").cloned().unwrap_or(Value::Null);
        let call = tools::describe(name, &input);
        let id = match str_of(body, "toolUseId") {
            Some(id) => id.to_owned(),
            None => format!("{response}#tool-{}", self.synthetic.wrapping_add(1)),
        };
        self.tool_kinds.insert(id.clone(), call.kind);
        let tool = ToolCall {
            id: ToolCallId::new(id),
            title: call.title,
            kind: call.kind,
            status: ToolCallStatus::Pending,
            content: call.diffs,
            locations: call.locations,
            raw_input: Some(input),
        };
        self.emit(move || SessionEventKind::ItemAdded(TranscriptItem::ToolCall(tool)));
    }

    /// A `ToolResults` record: one update per `toolResult`. A successful edit keeps its diff (no content replace).
    fn tool_results(&mut self, data: &Value) {
        for block in blocks(data) {
            if block.get("kind").and_then(Value::as_str) != Some("toolResult") {
                continue;
            }
            let Some(body) = block.get("data") else { continue };
            let Some(id) = str_of(body, "toolUseId").map(str::to_owned) else { continue };
            let failed = str_of(body, "status") == Some("error");
            let kind = self.tool_kinds.get(&id).copied().unwrap_or(ToolKind::Other);
            let mut update = ToolCallUpdate::new(ToolCallId::new(id));
            update.status = Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed });
            if failed || kind != ToolKind::Edit {
                let output = result_text(body);
                if !output.is_empty() {
                    update.content = Some(vec![ToolContent::Text {
                        text: truncate_chars(&output, TOOL_OUTPUT_MAX_CHARS),
                    }]);
                }
            }
            self.emit(move || SessionEventKind::ToolCallUpdated(update));
        }
    }
}

/// The `content` items of a record, or none.
fn blocks(data: &Value) -> impl Iterator<Item = &Value> {
    data.get("content").and_then(Value::as_array).into_iter().flatten()
}

/// A prompt's text blocks joined by a blank line; each image is `[image]`.
fn prompt_text(data: &Value) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for block in blocks(data) {
        match block.get("kind").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("data").and_then(Value::as_str).filter(|t| !t.trim().is_empty())
                {
                    parts.push(text);
                }
            }
            Some("image") => parts.push("[image]"),
            _ => {}
        }
    }
    parts.join("\n\n")
}

/// The text of a tool result: its text items and JSON items (rendered as JSON), joined by new lines.
fn result_text(body: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in blocks(body) {
        match part.get("kind").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = part.get("data").and_then(Value::as_str) {
                    parts.push(text.to_owned());
                }
            }
            Some("json") => {
                if let Some(value) = part.get("data") {
                    parts.push(value.to_string());
                }
            }
            _ => {}
        }
    }
    parts.join("\n")
}

/// A string member of an object, if present.
fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}
