// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds the newest branch of an `OpenClaw` file into a summary and a transcript (Codeg `parse_conversation_detail`
//! and `summaries_from_tree`, `openclaw.rs` lines 403-716). One pass serves both `read_meta` and `load`: with
//! `collect == false` only the summary is built, so the counts always agree.

use std::path::Path;

use dirigent_types::{
    MessageId, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent,
    Transcript, TranscriptItem,
};
use serde_json::Value;

use super::content::{strip_reply_marker, strip_user_prefix, working_dir};
use super::index::IndexEntry;
use super::tools::{arguments_of, kind_of, locations_of};
use super::tree::{Tree, message_role};
use crate::meta::{TokenUsage, push_unique_model};
use crate::text::{TOOL_OUTPUT_MAX_CHARS, title_from_text, truncate_chars};
use crate::timestamp::value_ms;

/// The summary and transcript of one branch.
#[derive(Debug, Default)]
pub(super) struct Folded {
    pub(super) transcript: Transcript,
    pub(super) cwd: Option<String>,
    pub(super) title: Option<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) models: Vec<String>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
}

/// Folds the newest branch of `tree`. `index` supplies the fallback model and title label.
pub(super) fn fold(tree: &Tree, home: Option<&Path>, index: Option<&IndexEntry>, collect: bool) -> Folded {
    let mut state = Fold {
        out: Folded { cwd: tree.session_cwd.clone(), ..Folded::default() },
        collect,
        home,
        prompt_title: None,
    };
    for id in tree.newest_branch() {
        let Some(record) = tree.get(&id) else { continue };
        if let Some(ms) = record.value.get("timestamp").and_then(value_ms) {
            state.out.first_ms = Some(state.out.first_ms.map_or(ms, |first| first.min(ms)));
            state.out.last_ms = Some(state.out.last_ms.map_or(ms, |last| last.max(ms)));
        }
        let Some(message) = record.value.get("message") else { continue };
        match message_role(record) {
            Some("user") => state.user(&id, message),
            Some("assistant") => state.assistant(&id, message),
            Some("toolResult") => state.tool_result(message),
            _ => {}
        }
    }
    let mut out = state.out;
    out.title = state.prompt_title.or_else(|| index.and_then(|entry| entry.label.clone()));
    if out.models.is_empty() {
        out.models.extend(index.and_then(|entry| entry.model.clone()));
    }
    out
}

/// The running state of one fold.
struct Fold<'a> {
    out: Folded,
    collect: bool,
    home: Option<&'a Path>,
    prompt_title: Option<String>,
}

impl Fold<'_> {
    /// Applies an event to the transcript when collecting; the closure is not run otherwise.
    fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(&make());
        }
    }

    /// A user prompt: metadata prefixes removed; a working directory tag sets the session's directory.
    fn user(&mut self, id: &str, message: &Value) {
        let mut cleaned = Vec::new();
        let mut first_raw: Option<&str> = None;
        for block in blocks(message) {
            if block.get("type").and_then(Value::as_str) != Some("text") {
                continue;
            }
            let Some(raw) = block.get("text").and_then(Value::as_str) else { continue };
            if first_raw.is_none() {
                first_raw = Some(raw);
            }
            let text = strip_user_prefix(raw);
            if !text.is_empty() {
                cleaned.push(text);
            }
        }
        if let Some(dir) = first_raw.and_then(|raw| working_dir(raw, self.home)) {
            self.out.cwd = Some(dir);
        }
        if cleaned.is_empty() {
            return;
        }
        let text = cleaned.join("\n\n");
        if self.prompt_title.is_none() {
            self.prompt_title = title_from_text(&text);
        }
        self.out.message_count += 1;
        let id = MessageId::new(id);
        self.emit(|| {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
        });
    }

    /// An assistant response: thinking, text runs and tool calls in block order, plus its model and usage.
    fn assistant(&mut self, id: &str, message: &Value) {
        if let Some(model) = message.get("model").and_then(Value::as_str) {
            push_unique_model(&mut self.out.models, model);
        }
        if let Some(usage) = message.get("usage") {
            self.out.usage.add(&TokenUsage {
                input_tokens: u64_at(usage, "input"),
                output_tokens: u64_at(usage, "output"),
                cache_read_tokens: u64_at(usage, "cacheRead"),
                cache_write_tokens: u64_at(usage, "cacheWrite"),
            });
        }
        let mut run: Option<String> = None;
        let mut texts = 0_u32;
        for (n, block) in blocks(message).iter().enumerate() {
            let kind = block.get("type").and_then(Value::as_str).unwrap_or_default();
            if kind == "text" {
                let text = block.get("text").and_then(Value::as_str).map_or("", strip_reply_marker);
                if !text.is_empty() {
                    run = Some(match run.take() {
                        Some(mut open) => {
                            open.push_str("\n\n");
                            open.push_str(text);
                            open
                        }
                        None => text.to_owned(),
                    });
                }
                continue;
            }
            if let Some(text) = run.take() {
                texts += 1;
                self.agent_text(id, texts, text);
            }
            match kind {
                "thinking" => self.thought(id, n, block),
                "toolCall" => self.tool_call(id, n, block),
                _ => {}
            }
        }
        if let Some(text) = run {
            texts += 1;
            self.agent_text(id, texts, text);
        }
    }

    fn agent_text(&mut self, id: &str, n: u32, text: String) {
        self.out.message_count += 1;
        let id = MessageId::new(format!("{id}#{n}"));
        self.emit(|| SessionEventKind::ItemAdded(TranscriptItem::AgentMessage { id, text }));
    }

    fn thought(&mut self, id: &str, n: usize, block: &Value) {
        let Some(text) = block.get("thinking").and_then(Value::as_str).filter(|text| !text.is_empty()) else {
            return;
        };
        let id = MessageId::new(format!("{id}#thinking{n}"));
        let text = text.to_owned();
        self.emit(|| SessionEventKind::ItemAdded(TranscriptItem::Thought { id, text }));
    }

    fn tool_call(&mut self, id: &str, n: usize, block: &Value) {
        let name = block.get("name").and_then(Value::as_str).unwrap_or("unknown").to_owned();
        let call_id =
            block.get("id").and_then(Value::as_str).map_or_else(|| format!("{id}#tool{n}"), str::to_owned);
        let arguments = arguments_of(block);
        let call = ToolCall {
            id: ToolCallId::new(call_id),
            kind: kind_of(&name),
            title: name,
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: locations_of(arguments),
            raw_input: arguments.cloned(),
        };
        self.emit(|| SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
    }

    /// A tool's result: its text output (truncated) and whether it failed.
    fn tool_result(&mut self, message: &Value) {
        let Some(call) = message.get("toolCallId").and_then(Value::as_str) else { return };
        let failed = message.get("isError").and_then(Value::as_bool).unwrap_or(false);
        let output = blocks(message)
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        let content = (!output.is_empty())
            .then(|| vec![ToolContent::Text { text: truncate_chars(&output, TOOL_OUTPUT_MAX_CHARS) }]);
        let update = ToolCallUpdate {
            id: ToolCallId::new(call),
            title: None,
            kind: None,
            status: Some(if failed { ToolCallStatus::Failed } else { ToolCallStatus::Completed }),
            content,
            locations: None,
            raw_input: None,
        };
        self.emit(|| SessionEventKind::ToolCallUpdated(update));
    }
}

/// The content blocks of a message; empty when it has none or the field has another type.
fn blocks(message: &Value) -> &[Value] {
    match message.get("content").and_then(Value::as_array) {
        Some(items) => items.as_slice(),
        None => &[],
    }
}

/// A non-negative integer field, 0 when absent or of another type.
fn u64_at(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}
