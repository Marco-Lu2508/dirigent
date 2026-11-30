// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Codex rollout records into a summary and a transcript, in one pass. Ported from Codeg's
//! `parse_jsonl_summary` (`src-tauri/src/parsers/codex.rs`, lines 666-1106) and the `event_msg` arms of
//! `parse_conversation_detail` (3873-4540), reduced to what Dirigent's transcript model shows. The `response_item`
//! half lives in `items.rs`.

use std::collections::HashSet;

use dirigent_types::{MessageId, NoticeLevel, SessionEventKind, StopReason, Transcript, TranscriptItem};
use serde_json::Value;

use crate::meta::{TokenUsage, push_unique_model};
use crate::text::title_from_text;
use crate::timestamp::value_ms;

/// The summary and transcript of a finished pass.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    /// The thread id from the first `session_meta` record.
    pub(super) thread: Option<String>,
    pub(super) cwd: Option<String>,
    pub(super) git_branch: Option<String>,
    pub(super) models: Vec<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
    /// The first prompt as a title, used when the session index has no name.
    pub(super) prompt_title: Option<String>,
}

/// One pass over a rollout. With `collect == false` only the summary is built.
#[derive(Debug)]
pub(super) struct Folder {
    collect: bool,
    /// The file has `event_msg.user_message` records. Then user and agent text comes from `event_msg` only, and
    /// `response_item.message` copies are duplicates; without them (older CLIs) `response_item` is the only source.
    pub(super) event_messages: bool,
    /// Records seen so far; numbers the ids of messages and calls that have none of their own.
    pub(super) seq: u64,
    session_seen: bool,
    /// The thought an `agent_reasoning` fragment joins, while no message or tool record came in between.
    pub(super) last_reasoning: Option<MessageId>,
    /// Calls that are `apply_patch` edits, so a successful result keeps the patch as content.
    pub(super) patch_calls: HashSet<String>,
    /// `update_plan` calls, whose results are not shown.
    pub(super) plan_calls: HashSet<String>,
    latest_usage: Option<TokenUsage>,
    pub(super) out: Finished,
}

impl Folder {
    pub(super) fn new(collect: bool, event_messages: bool) -> Self {
        Self {
            collect,
            event_messages,
            seq: 0,
            session_seen: false,
            last_reasoning: None,
            patch_calls: HashSet::new(),
            plan_calls: HashSet::new(),
            latest_usage: None,
            out: Finished::default(),
        }
    }

    /// Takes in one record. Unknown kinds are ignored.
    pub(super) fn feed(&mut self, record: &Value) {
        self.seq = self.seq.saturating_add(1);
        self.note_time(record);
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        if kind == "compacted" {
            self.last_reasoning = None;
            self.emit(|| {
                SessionEventKind::ItemAdded(TranscriptItem::Notice {
                    level: NoticeLevel::Info,
                    text: "Context compacted".to_owned(),
                })
            });
            return;
        }
        let Some(payload) = record.get("payload") else { return };
        let payload_kind = payload.get("type").and_then(Value::as_str).unwrap_or_default();
        // Reasoning fragments continue each other across token counts, not across anything else.
        let keeps_reasoning =
            kind == "event_msg" && matches!(payload_kind, "agent_reasoning" | "token_count");
        if !keeps_reasoning {
            self.last_reasoning = None;
        }
        match kind {
            "session_meta" => self.session_meta(payload),
            "turn_context" => self.turn_context(payload),
            "event_msg" => self.event(payload_kind, payload),
            "response_item" => self.response_item(payload),
            _ => {}
        }
    }

    /// Ends the pass.
    pub(super) fn finish(mut self) -> Finished {
        self.out.usage = self.latest_usage.unwrap_or_default();
        self.out
    }

    /// Applies an event to the transcript when collecting; the closure is not even run otherwise.
    pub(super) fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(&make());
        }
    }

    /// Counts a message and shows it as a user prompt. Images in the prompt are already `[image]` in `text`.
    pub(super) fn push_user(&mut self, id: String, text: String) {
        self.last_reasoning = None;
        if self.out.prompt_title.is_none() {
            self.out.prompt_title = title_from_text(&text);
        }
        self.out.message_count = self.out.message_count.saturating_add(1);
        let id = MessageId::new(id);
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
        });
    }

    /// Counts a message and shows it as agent text.
    pub(super) fn push_agent(&mut self, id: String, text: String) {
        self.last_reasoning = None;
        self.out.message_count = self.out.message_count.saturating_add(1);
        let id = MessageId::new(id);
        self.emit(move || SessionEventKind::AgentMessageChunk { id, text });
    }

    fn note_time(&mut self, record: &Value) {
        let Some(ms) = record.get("timestamp").and_then(value_ms) else { return };
        self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
        self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
    }

    /// The first header is the thread's own; a later one (a fork's parent) is ignored.
    fn session_meta(&mut self, payload: &Value) {
        if self.session_seen {
            return;
        }
        self.session_seen = true;
        self.out.thread = text_at(payload, "/id");
        self.out.cwd = text_at(payload, "/cwd");
        self.out.git_branch = text_at(payload, "/git/branch");
    }

    fn turn_context(&mut self, payload: &Value) {
        if let Some(model) = text_at(payload, "/model") {
            push_unique_model(&mut self.out.models, &model);
        }
    }

    fn event(&mut self, kind: &str, payload: &Value) {
        match kind {
            "user_message" => self.user_message(payload),
            "agent_message" => {
                if let Some(text) = raw_text(payload, "/message") {
                    let id = format!("agent-{}", self.seq);
                    self.push_agent(id, text.to_owned());
                }
            }
            "agent_reasoning" => self.reasoning(payload),
            "token_count" => {
                if let Some(total) = payload.pointer("/info/total_token_usage") {
                    self.latest_usage = Some(codex_usage(total));
                }
            }
            "turn_aborted" => {
                self.emit(|| SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled });
            }
            _ => {}
        }
    }

    fn user_message(&mut self, payload: &Value) {
        let mut parts = Vec::new();
        if let Some(text) = raw_text(payload, "/message").filter(|text| !is_injected(text)) {
            parts.push(text.trim().to_owned());
        }
        let images = payload.get("images").and_then(Value::as_array).map_or(0, Vec::len);
        parts.extend(std::iter::repeat_n("[image]".to_owned(), images));
        if parts.is_empty() {
            return;
        }
        let id = format!("user-{}", self.seq);
        self.push_user(id, parts.join("\n\n"));
    }

    /// Reasoning fragments of one response join one thought; their text is appended as it is.
    fn reasoning(&mut self, payload: &Value) {
        let Some(text) = raw_text(payload, "/text") else { return };
        let id = match self.last_reasoning.clone() {
            Some(id) => id,
            None => MessageId::new(format!("reasoning-{}", self.seq)),
        };
        self.last_reasoning = Some(id.clone());
        let text = text.to_owned();
        self.emit(move || SessionEventKind::ThoughtChunk { id, text });
    }
}

/// The text at a JSON pointer, trimmed; `None` when missing or blank.
pub(super) fn text_at(value: &Value, pointer: &str) -> Option<String> {
    raw_text(value, pointer).map(|text| text.trim().to_owned())
}

/// The untrimmed text at a JSON pointer; `None` when missing or blank.
pub(super) fn raw_text<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str).filter(|text| !text.trim().is_empty())
}

/// Codex's injected context: AGENTS.md instructions and the environment block are sent to the model, not typed by
/// the user.
pub(super) fn is_injected(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("<environment_context>")
        || trimmed.starts_with("<user_instructions>")
        || trimmed.starts_with("# AGENTS.md instructions")
}

/// A `total_token_usage` object as Dirigent counts it: cached input is a cache read, the rest is input.
fn codex_usage(total: &Value) -> TokenUsage {
    let count = |key: &str| total.get(key).and_then(Value::as_u64).unwrap_or(0);
    let cached = count("cached_input_tokens");
    TokenUsage {
        input_tokens: count("input_tokens").saturating_sub(cached),
        output_tokens: count("output_tokens"),
        cache_read_tokens: cached,
        cache_write_tokens: 0,
    }
}
