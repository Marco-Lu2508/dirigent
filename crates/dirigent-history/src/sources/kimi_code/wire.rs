// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Kimi Code `wire.jsonl` records into a summary and a transcript, in one pass. Ported from Codeg's
//! `parse_wire` (`src-tauri/src/parsers/kimi_code.rs`, lines 352-608) and `prompt_display` (705-751), reduced to what
//! Dirigent's transcript model shows. Not ported: sub-agent streams, fork inheritance, skill and plugin slash-command
//! prompts, sub-agent results, image capture, context-window occupancy and Codeg's hook and attachment filters.

use std::collections::HashSet;

use dirigent_types::{
    MessageId, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent,
    Transcript, TranscriptItem,
};
use serde_json::Value;

use super::tools::{self, EXIT_PLAN_MODE};
use crate::meta::TokenUsage;
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};
use crate::timestamp::value_ms;

/// The summary and transcript of one pass.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
    /// The model alias the config recorded (the log usually names the real model).
    pub(super) model_alias: Option<String>,
    /// The first prompt the user typed, for titles.
    pub(super) first_prompt: Option<String>,
}

/// One pass over a `wire.jsonl`. With `collect == false` only the summary is built.
#[derive(Debug)]
pub(super) struct Builder {
    collect: bool,
    out: Finished,
    seq: u32,
    /// `promptId` of the running turn, so a steer that repeats it is not shown twice.
    prompt_id: Option<String>,
    /// The agent message and thought a following chunk continues.
    open_text: Option<MessageId>,
    open_thought: Option<MessageId>,
    /// `ExitPlanMode` calls, whose results Kimi may report as errors although the plan was accepted.
    plan_review_calls: HashSet<String>,
    users: u32,
    agents: u32,
}

impl Builder {
    pub(super) fn new(collect: bool) -> Self {
        Self {
            collect,
            out: Finished::default(),
            seq: 0,
            prompt_id: None,
            open_text: None,
            open_thought: None,
            plan_review_calls: HashSet::new(),
            users: 0,
            agents: 0,
        }
    }

    /// Takes in one record. Unknown record kinds are ignored.
    pub(super) fn feed(&mut self, record: &Value) {
        match record.get("type").and_then(Value::as_str).unwrap_or_default() {
            "config.update" => self.config(record),
            "turn.prompt" => self.prompt(record, false),
            "turn.steer" => self.prompt(record, true),
            "context.append_loop_event" => {
                if let Some(event) = record.get("event") {
                    self.event(record, event);
                }
            }
            "usage.record" => self.usage(record),
            _ => {}
        }
    }

    /// Ends the pass.
    pub(super) fn finish(mut self) -> Finished {
        self.out.message_count = self.users.saturating_add(self.agents);
        self.out
    }

    fn config(&mut self, record: &Value) {
        let alias = record.get("modelAlias").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
        if let Some(alias) = alias {
            self.out.model_alias.get_or_insert_with(|| alias.to_owned());
        }
    }

    /// A user prompt (`turn.prompt`) or a message sent into a running turn (`turn.steer`).
    fn prompt(&mut self, record: &Value, steer: bool) {
        if steer {
            let repeats = self.prompt_id.is_some()
                && record.get("messageId").and_then(Value::as_str) == self.prompt_id.as_deref();
            if repeats {
                return;
            }
        } else {
            self.prompt_id = record.get("promptId").and_then(Value::as_str).map(str::to_owned);
        }
        self.close_open();
        let Some(text) = prompt_text(record) else { return };
        self.note_time(record);
        self.users = self.users.saturating_add(1);
        if self.out.first_prompt.is_none() {
            self.out.first_prompt = Some(text.clone());
        }
        let id = MessageId::new(self.new_id("user"));
        self.emit(|| {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
        });
    }

    fn event(&mut self, record: &Value, event: &Value) {
        let kind = event.get("type").and_then(Value::as_str).unwrap_or_default();
        if matches!(kind, "content.part" | "tool.call" | "tool.result") {
            self.note_time(record);
        }
        match kind {
            "content.part" => self.part(event.get("part")),
            "tool.call" => self.tool_call(event),
            "tool.result" => self.tool_result(event),
            _ => {} // step.begin and step.end carry nothing renderable.
        }
    }

    fn part(&mut self, part: Option<&Value>) {
        let Some(part) = part else { return };
        match part.get("type").and_then(Value::as_str).unwrap_or_default() {
            "text" => {
                let text = part.get("text").and_then(Value::as_str).unwrap_or_default();
                if !text.trim().is_empty() {
                    self.agent_text(text);
                }
            }
            "think" => {
                let text = part.get("think").and_then(Value::as_str).unwrap_or_default();
                if !text.trim().is_empty() {
                    self.thought(text);
                }
            }
            _ => {}
        }
    }

    /// Adjacent text parts of one response form one agent message; their blocks are joined with a blank line.
    fn agent_text(&mut self, text: &str) {
        self.open_thought = None;
        let chunk = if self.open_text.is_some() {
            format!("\n\n{text}")
        } else {
            self.agents = self.agents.saturating_add(1);
            self.open_text = Some(MessageId::new(self.new_id("text")));
            text.to_owned()
        };
        let Some(id) = self.open_text.clone() else { return };
        self.emit(|| SessionEventKind::AgentMessageChunk { id, text: chunk });
    }

    /// Adjacent reasoning fragments join directly, without a separator.
    fn thought(&mut self, text: &str) {
        self.open_text = None;
        let id = if let Some(id) = self.open_thought.clone() {
            id
        } else {
            let id = MessageId::new(self.new_id("think"));
            self.open_thought = Some(id.clone());
            id
        };
        let text = text.to_owned();
        self.emit(|| SessionEventKind::ThoughtChunk { id, text });
    }

    fn tool_call(&mut self, event: &Value) {
        self.close_open();
        let Some(call_id) = event.get("toolCallId").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        let name = event.get("name").and_then(Value::as_str).unwrap_or("unknown");
        let args = event.get("args").filter(|value| !value.is_null());
        if name == EXIT_PLAN_MODE {
            self.plan_review_calls.insert(call_id.clone());
        }
        let call = ToolCall {
            id: ToolCallId::new(call_id),
            title: tools::title_of(name, args),
            kind: tools::kind_of(name),
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: tools::locations_of(args),
            raw_input: args.cloned(),
        };
        self.emit(|| SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
    }

    fn tool_result(&mut self, event: &Value) {
        self.close_open();
        let Some(call_id) = event.get("toolCallId").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        let result = event.get("result");
        let raw_output = result.and_then(|r| r.get("output")).and_then(Value::as_str);
        let is_error = result.and_then(|r| r.get("isError")).and_then(Value::as_bool).unwrap_or(false);
        let plan_accepted =
            self.plan_review_calls.contains(&call_id) && raw_output.is_some_and(tools::plan_review_kept_ok);
        let status =
            if is_error && !plan_accepted { ToolCallStatus::Failed } else { ToolCallStatus::Completed };
        let content = result
            .and_then(output_text)
            .map(|text| vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]);
        let update = ToolCallUpdate {
            id: ToolCallId::new(call_id),
            title: None,
            kind: None,
            status: Some(status),
            content,
            locations: None,
            raw_input: None,
        };
        self.emit(|| SessionEventKind::ToolCallUpdated(update));
    }

    /// Per-step usage records add up to the usage of the session.
    fn usage(&mut self, record: &Value) {
        let Some(usage) = record.get("usage") else { return };
        let field = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
        self.out.usage.add(&TokenUsage {
            input_tokens: field("inputOther"),
            output_tokens: field("output"),
            cache_read_tokens: field("inputCacheRead"),
            cache_write_tokens: field("inputCacheCreation"),
        });
    }

    /// Widens the session's first and last times with a record's time.
    fn note_time(&mut self, record: &Value) {
        let Some(ms) = record.get("time").and_then(value_ms) else { return };
        self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
        self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
    }

    /// Ends the open agent message and thought, so the next text or reasoning starts a new item.
    fn close_open(&mut self) {
        self.open_text = None;
        self.open_thought = None;
    }

    fn new_id(&mut self, prefix: &str) -> String {
        self.seq = self.seq.saturating_add(1);
        format!("kimi-{prefix}-{}", self.seq)
    }

    fn emit(&mut self, kind: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            let event = kind();
            self.out.transcript.apply(&event);
        }
    }
}

/// The text of a typed prompt: its text blocks joined with a blank line, images as `[image]`. Prompts that
/// Kimi opened for another origin (a skill, a plugin command, a sub-agent task) are not the user's words.
fn prompt_text(record: &Value) -> Option<String> {
    let origin = record.pointer("/origin/kind").and_then(Value::as_str);
    if !matches!(origin, None | Some("user")) {
        return None;
    }
    let parts = record.get("input").and_then(Value::as_array)?;
    let blocks: Vec<String> = parts
        .iter()
        .filter_map(|part| match part.get("type").and_then(Value::as_str)? {
            "text" => part.get("text").and_then(Value::as_str).map(str::to_owned),
            "image_url" | "image" => Some("[image]".to_owned()),
            _ => None,
        })
        .filter(|block| !block.trim().is_empty())
        .collect();
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

/// A tool result's output as text: a string as it is, any other JSON value serialized.
fn output_text(result: &Value) -> Option<String> {
    match result.get("output")? {
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Null => None,
        other => serde_json::to_string(other).ok(),
    }
}
