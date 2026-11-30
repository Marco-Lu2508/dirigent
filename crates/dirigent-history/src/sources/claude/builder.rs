// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds Claude Code records into a summary and a transcript, in one pass. Ported from Codeg's
//! `ClaudeRecordAccumulator::feed_value` and `parse_jsonl_summary` (`src-tauri/src/parsers/claude.rs`, lines
//! 1522-1677 and 1803-2815), reduced to what Dirigent's transcript model shows. The assistant half lives in
//! `assistant.rs`.

use std::collections::{HashMap, HashSet};

use dirigent_types::{MessageId, NoticeLevel, SessionEventKind, StopReason, Transcript, TranscriptItem};
use serde_json::Value;

use super::records::{
    clean_user_text, displayed_title, is_compact_summary, is_interrupt_marker, is_meta, queued_human_prompt,
    slash_command_display, str_at,
};
use crate::meta::TokenUsage;
use crate::text::title_from_text;
use crate::timestamp::value_ms;

/// What the previous record left open, so adjacent pieces of one response join one transcript item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Last {
    /// Nothing that can be continued.
    Other,
    /// An agent message of API response `api`.
    Text { api: String, id: MessageId },
    /// A thought of API response `api`.
    Thought { api: String, id: MessageId },
}

/// The summary half of a finished pass.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    pub(super) cwd: Option<String>,
    pub(super) git_branch: Option<String>,
    pub(super) title: Option<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) models: Vec<String>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
}

/// One pass over a session file. With `collect == false` only the summary is built.
#[derive(Debug)]
pub(super) struct Builder {
    pub(super) collect: bool,
    pub(super) out: Finished,
    pub(super) last: Last,
    /// A stop reason waiting until every block of its response has been read.
    pub(super) pending_stop: Option<(String, StopReason)>,
    pub(super) synthetic_ids: u32,
    /// Edit tool calls whose diff stays as their content when they succeed.
    pub(super) keeps_diff: HashSet<String>,
    /// `TodoWrite` calls, shown as the plan; their results are noise.
    pub(super) plan_calls: HashSet<String>,
    /// Largest usage seen per API message id: Claude Code repeats a response's usage on every block line.
    pub(super) usage_by_message: HashMap<String, TokenUsage>,
    seen_uuids: HashSet<String>,
    custom_title: Option<String>,
    ai_title: Option<String>,
    summary_title: Option<String>,
    prompt_title: Option<String>,
}

impl Builder {
    pub(super) fn new(collect: bool) -> Self {
        Self {
            collect,
            out: Finished::default(),
            last: Last::Other,
            pending_stop: None,
            synthetic_ids: 0,
            keeps_diff: HashSet::new(),
            plan_calls: HashSet::new(),
            usage_by_message: HashMap::new(),
            seen_uuids: HashSet::new(),
            custom_title: None,
            ai_title: None,
            summary_title: None,
            prompt_title: None,
        }
    }

    /// Takes in one record. Records already seen (a resume writes the history out again with the same uuids)
    /// and non-conversation records are skipped.
    pub(super) fn feed(&mut self, record: &Value) {
        if let Some(uuid) = record.get("uuid").and_then(Value::as_str).filter(|uuid| !uuid.is_empty())
            && !self.seen_uuids.insert(uuid.to_owned())
        {
            return;
        }
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        if matches!(kind, "file-history-snapshot" | "progress" | "queue-operation") || is_meta(record) {
            return;
        }
        self.note_session_fields(record);
        match kind {
            "custom-title" => keep_title(&mut self.custom_title, record, "customTitle"),
            "ai-title" => keep_title(&mut self.ai_title, record, "aiTitle"),
            "summary" => keep_title(&mut self.summary_title, record, "summary"),
            "user" => self.user(record),
            "assistant" => self.assistant(record),
            "attachment" => {
                if let Some(prompt) = queued_human_prompt(record) {
                    self.flush_stop();
                    self.user_content(record, prompt);
                }
            }
            "system" => self.system(record),
            _ => {}
        }
    }

    /// Ends the pass.
    pub(super) fn finish(mut self) -> Finished {
        self.flush_stop();
        for usage in self.usage_by_message.values() {
            self.out.usage.add(usage);
        }
        self.out.title = self.custom_title.or(self.ai_title).or(self.summary_title).or(self.prompt_title);
        self.out
    }

    fn note_session_fields(&mut self, record: &Value) {
        if self.out.cwd.is_none() {
            self.out.cwd = str_at(record, "/cwd").map(str::to_owned);
        }
        if self.out.git_branch.is_none() {
            self.out.git_branch = str_at(record, "/gitBranch").map(str::to_owned);
        }
        if let Some(ms) = record.get("timestamp").and_then(value_ms) {
            self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
            self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
        }
    }

    /// Applies an event to the transcript when collecting; the closure is not even run otherwise.
    pub(super) fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(&make());
        }
    }

    /// A fresh id that no record of the file uses.
    pub(super) fn synthetic_id(&mut self, prefix: &str) -> MessageId {
        self.synthetic_ids += 1;
        MessageId::new(format!("{prefix}#{}", self.synthetic_ids))
    }

    /// Emits the stop reason of the previous response, once all of its blocks are in.
    pub(super) fn flush_stop(&mut self) {
        if let Some((_, stop_reason)) = self.pending_stop.take() {
            self.last = Last::Other;
            self.emit(move || SessionEventKind::TurnEnded { stop_reason });
        }
    }

    fn user(&mut self, record: &Value) {
        self.flush_stop();
        if is_interrupt_marker(record) {
            self.last = Last::Other;
            self.emit(|| SessionEventKind::TurnEnded { stop_reason: StopReason::Cancelled });
            return;
        }
        if is_compact_summary(record) {
            return;
        }
        if let Some(content) = record.pointer("/message/content") {
            self.user_content(record, content);
        }
    }

    /// A user prompt: text blocks become one user message; tool results update their tool calls.
    fn user_content(&mut self, record: &Value, content: &Value) {
        let mut texts: Vec<String> = Vec::new();
        match content {
            Value::String(text) => {
                texts.extend(slash_command_display(text).or_else(|| clean_user_text(text)));
            }
            Value::Array(blocks) => {
                for block in blocks {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            texts.extend(block.get("text").and_then(Value::as_str).and_then(clean_user_text));
                        }
                        Some("image") => texts.push("[image]".to_owned()),
                        Some("tool_result" | "server_tool_result") => self.tool_result(block),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        if texts.is_empty() {
            return;
        }
        let text = texts.join("\n\n");
        if self.prompt_title.is_none() {
            self.prompt_title = title_from_text(&text);
        }
        let id = match record.get("uuid").and_then(Value::as_str).filter(|uuid| !uuid.is_empty()) {
            Some(uuid) => MessageId::new(uuid),
            None => self.synthetic_id("user"),
        };
        self.out.message_count += 1;
        self.last = Last::Other;
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::UserMessage { id, text, attachments: Vec::new() })
        });
    }

    fn system(&mut self, record: &Value) {
        self.flush_stop();
        if record.get("subtype").and_then(Value::as_str) != Some("compact_boundary") {
            return;
        }
        self.last = Last::Other;
        let text = match str_at(record, "/compactMetadata/trigger") {
            Some(trigger) => format!("Context compacted ({trigger})"),
            None => "Context compacted".to_owned(),
        };
        self.emit(move || {
            SessionEventKind::ItemAdded(TranscriptItem::Notice { level: NoticeLevel::Info, text })
        });
    }
}

/// The newest non-blank title of a title record wins.
fn keep_title(slot: &mut Option<String>, record: &Value, field: &str) {
    if let Some(title) = record.get(field).and_then(Value::as_str).and_then(displayed_title) {
        *slot = Some(title);
    }
}
