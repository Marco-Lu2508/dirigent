// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! One pass over a `CodeBuddy` session file: the summary, and the transcript when `collect` is set. The per-record
//! handling lives in `messages.rs`; this module owns the state, the titles and the summary (`Codeg`
//! `src-tauri/src/parsers/codebuddy.rs`, lines 567-602 for titles and 333-347 for the summary fields).

use std::collections::HashSet;

use dirigent_types::{MessageId, SessionEventKind, Transcript};
use serde_json::Value;

use super::records::{is_content_record, is_placeholder_title, record_cwd, record_model, record_ms};
use crate::meta::{TokenUsage, push_unique_model};
use crate::text::{title_from_text, truncate_chars};

/// The summary half of a finished pass, plus the transcript when it was collected.
#[derive(Debug, Default)]
pub(super) struct Finished {
    pub(super) transcript: Transcript,
    pub(super) cwd: Option<String>,
    pub(super) title: Option<String>,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    pub(super) models: Vec<String>,
    pub(super) message_count: u32,
    pub(super) usage: TokenUsage,
}

/// The state of one pass. With `collect == false` only the summary is built.
#[derive(Debug)]
pub(super) struct Builder {
    pub(super) collect: bool,
    pub(super) out: Finished,
    /// Calls whose diff stays as their content when they succeed.
    pub(super) keeps_diff: HashSet<String>,
    /// `TodoWrite`-style calls shown as the plan; their results are noise.
    pub(super) plan_calls: HashSet<String>,
    synthetic: u32,
    custom_title: Option<String>,
    ai_title: Option<String>,
    topic_title: Option<String>,
    first_prompt_title: Option<String>,
}

impl Builder {
    #[must_use]
    pub(super) fn new(collect: bool) -> Self {
        Self {
            collect,
            out: Finished::default(),
            keeps_diff: HashSet::new(),
            plan_calls: HashSet::new(),
            synthetic: 0,
            custom_title: None,
            ai_title: None,
            topic_title: None,
            first_prompt_title: None,
        }
    }

    /// Takes in one record. Unknown kinds are ignored; a record without a usable timestamp still counts.
    pub(super) fn feed(&mut self, record: &Value) {
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        if is_content_record(kind)
            && let Some(ms) = record_ms(record)
        {
            self.out.first_ms = Some(self.out.first_ms.map_or(ms, |first| first.min(ms)));
            self.out.last_ms = Some(self.out.last_ms.map_or(ms, |last| last.max(ms)));
        }
        if self.out.cwd.is_none() {
            self.out.cwd = record_cwd(record);
        }
        if let Some(model) = record_model(record) {
            push_unique_model(&mut self.out.models, &model);
        }
        match kind {
            "custom-title" => keep_title(&mut self.custom_title, record, "customTitle", false),
            "ai-title" => keep_title(&mut self.ai_title, record, "aiTitle", true),
            "topic" => keep_title(&mut self.topic_title, record, "topic", true),
            "message" => match record.get("role").and_then(Value::as_str) {
                Some("user") => self.user(record),
                Some("assistant") => self.assistant(record),
                _ => {}
            },
            "reasoning" => self.reasoning(record),
            "function_call" => self.function_call(record),
            "function_call_result" => self.function_result(record),
            _ => {}
        }
    }

    /// Ends the pass. Title precedence: the user's rename, the generated title, the topic, the first prompt.
    pub(super) fn finish(mut self) -> Finished {
        self.out.title = self.custom_title.or(self.ai_title).or(self.topic_title).or(self.first_prompt_title);
        self.out
    }

    /// Applies an event to the transcript when collecting; the closure does not even run otherwise.
    pub(super) fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(&make());
        }
    }

    /// The record's own `id`, or a fresh id no other record of the file uses.
    pub(super) fn record_id(&mut self, record: &Value, prefix: &str) -> MessageId {
        match record.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) {
            Some(id) => MessageId::new(id),
            None => self.synthetic_id(prefix),
        }
    }

    pub(super) fn synthetic_id(&mut self, prefix: &str) -> MessageId {
        self.synthetic += 1;
        MessageId::new(format!("{prefix}#{}", self.synthetic))
    }

    /// Records the first usable prompt as the title fallback.
    pub(super) fn note_prompt(&mut self, text: &str) {
        if self.first_prompt_title.is_none() {
            self.first_prompt_title = title_from_text(text);
        }
    }
}

/// Keeps the latest non-empty title of a kind. Generated titles skip `CodeBuddy`'s placeholders; a user rename is
/// taken verbatim. Titles are cut to 100 characters.
fn keep_title(slot: &mut Option<String>, record: &Value, field: &str, generated: bool) {
    let Some(text) = record.get(field).and_then(Value::as_str).map(str::trim) else { return };
    if text.is_empty() || (generated && is_placeholder_title(text)) {
        return;
    }
    *slot = Some(truncate_chars(text, 100));
}
