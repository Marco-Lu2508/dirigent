// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! The pi session format, shared by every agent that writes it (`pi`, `oh-my-pi`, `Prime Agent`, `OpenClaw`'s pi-style
//! trees): the active-branch walk ([`tree`]) and the fold of the conversation records into a summary and a
//! transcript ([`fold`]). Ported from Codeg's `parsers/pi.rs`: `parse_session` (587-685), `parse_message_record`
//! (1011-1119), `parse_bash_execution` (1256-1319), `parse_compaction` (1144-1197) and the title rule (1642).
//!
//! Family contract (for H5 and H6): a family source calls [`tree::read_session`], then [`fold`], and fills the
//! `SessionMeta` fields the agent adds (`parent`, the native id rule, the cwd fallback). It does not re-parse.
//!
//! Left out of the port, with the reason: records off the active branch are dropped from the transcript and from
//! usage, where Codeg also counts their spend (Dirigent shows what the conversation shows); branch summaries and
//! `custom_message` records are not shown (Dirigent has no system item); pi-acp's generated-name heuristic is
//! not applied, so a session named by pi-acp takes its first prompt as title; `usage` entries are not summed.

pub(super) mod content;
pub(super) mod entries;
pub(super) mod tools;
pub(super) mod tree;

use std::collections::HashMap;

use dirigent_types::{SessionEventKind, Transcript};
use serde_json::Value;

use crate::meta::{TokenUsage, push_unique_model};
use crate::text::title_from_text;
use crate::timestamp::value_ms;
use tree::Session;

/// The summary and transcript of one pi-format session.
#[derive(Debug, Default)]
pub struct Folded {
    /// The conversation on the active branch, in Dirigent's model.
    pub transcript: Transcript,
    /// The header `cwd`.
    pub cwd: Option<String>,
    /// The header's git branch (`gitBranch`, or `git.branch`), for families that write one.
    pub git_branch: Option<String>,
    /// The newest `session_info` name, else the first prompt as a title.
    pub title: Option<String>,
    /// Earliest timestamp of the header and of the active-branch entries, in milliseconds.
    pub first_ms: Option<i64>,
    /// Latest of the same, in milliseconds.
    pub last_ms: Option<i64>,
    /// Distinct models in first-use order.
    pub models: Vec<String>,
    /// User messages plus agent messages (an assistant message with text).
    pub message_count: u32,
    /// Usage, each model response counted once.
    pub usage: TokenUsage,
}

/// The fold state: what the entries seen so far have contributed.
pub(crate) struct Acc {
    collect: bool,
    pub(crate) transcript: Transcript,
    pub(crate) models: Vec<String>,
    pub(crate) message_count: u32,
    pub(crate) first_prompt: Option<String>,
    pub(crate) first_ms: Option<i64>,
    pub(crate) last_ms: Option<i64>,
    /// Largest usage per response id: pi writes one message per response, but a re-read may repeat it.
    usage_by_response: HashMap<String, TokenUsage>,
}

impl Acc {
    fn new(collect: bool) -> Self {
        Self {
            collect,
            transcript: Transcript::new(),
            models: Vec::new(),
            message_count: 0,
            first_prompt: None,
            first_ms: None,
            last_ms: None,
            usage_by_response: HashMap::new(),
        }
    }

    /// Applies an event to the transcript when collecting; the closure is not run otherwise.
    pub(crate) fn emit(&mut self, make: impl FnOnce() -> SessionEventKind) {
        if self.collect {
            self.transcript.apply(&make());
        }
    }

    pub(crate) fn note_time(&mut self, value: &Value) {
        if let Some(ms) = value.get("timestamp").and_then(value_ms) {
            self.first_ms = Some(self.first_ms.map_or(ms, |first| first.min(ms)));
            self.last_ms = Some(self.last_ms.map_or(ms, |last| last.max(ms)));
        }
    }

    pub(crate) fn note_model(&mut self, model: &str) {
        push_unique_model(&mut self.models, model);
    }

    /// Keeps the largest usage seen for one response id.
    pub(crate) fn claim_usage(&mut self, response: &str, usage: TokenUsage) {
        let held = self.usage_by_response.entry(response.to_owned()).or_default();
        if usage.total() > held.total() {
            *held = usage;
        }
    }

    fn finish_usage(&self) -> TokenUsage {
        let mut total = TokenUsage::default();
        for usage in self.usage_by_response.values() {
            total.add(usage);
        }
        total
    }
}

/// Folds the active branch of `session` into a [`Folded`]. With `collect == false` only the summary is built, and
/// the transcript stays empty; the summary is the same either way.
#[must_use]
pub fn fold(session: &Session, collect: bool) -> Folded {
    let mut acc = Acc::new(collect);
    if let Some(header) = &session.header {
        acc.note_time(header);
    }
    for (index, value) in session.active_entries() {
        acc.note_time(value);
        entries::fold_entry(&mut acc, index, value);
    }
    let usage = acc.finish_usage();
    let title = session_name(session).or_else(|| acc.first_prompt.as_deref().and_then(title_from_text));
    let header = session.header.as_ref();
    Folded {
        transcript: acc.transcript,
        cwd: header.and_then(|h| non_empty_str(h, "cwd")),
        git_branch: header
            .and_then(|h| non_empty_str(h, "gitBranch").or_else(|| non_empty_str_at(h, "/git/branch"))),
        title,
        first_ms: acc.first_ms,
        last_ms: acc.last_ms,
        models: acc.models,
        message_count: acc.message_count,
        usage,
    }
}

/// The newest `session_info` name over every entry, as pi's `getSessionName()` reads it: the last one wins, and
/// an empty last one clears the name. Runs over all entries, not the branch, so a rename on an abandoned branch
/// still names the session.
fn session_name(session: &Session) -> Option<String> {
    session
        .entries
        .iter()
        .rev()
        .find(|value| value.get("type").and_then(Value::as_str) == Some("session_info"))
        .and_then(|value| non_empty_str(value, "name"))
}

/// A trimmed, non-empty string field.
pub(crate) fn non_empty_str(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn non_empty_str_at(value: &Value, pointer: &str) -> Option<String> {
    value.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}
