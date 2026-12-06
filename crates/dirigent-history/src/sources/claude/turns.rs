//! Per-turn usage of one Claude Code session file (PI23).
//!
//! Same record rules as the session parser in `builder.rs`: a repeated uuid is skipped, and a response's usage
//! (repeated on every block line of that response) is counted once per API message id, keeping the largest copy.
//! A turn is the ordinal of the user prompt that started it; prompts are counted the way the transcript counts them.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use super::records::{is_compact_summary, is_interrupt_marker, is_meta, queued_human_prompt, str_at};
use crate::jsonl;
use crate::timestamp::value_ms;
use crate::usage::{UsageError, UsageReport, UsageSample, count, missing_turns};

/// Reads the per-turn usage of one session file. `session_id` labels every sample.
pub(crate) fn turn_samples(path: &Path, session_id: &str) -> Result<UsageReport, UsageError> {
    let mut walk = Walk::default();
    jsonl::read_file(path, |record| walk.feed(&record))?;
    Ok(walk.finish(session_id))
}

#[derive(Default)]
struct Walk {
    seen_uuids: HashSet<String>,
    /// Prompts seen so far; the current turn is `prompts - 1` (0 before the first prompt).
    prompts: u32,
    /// The first sample of each API message id, replaced by a larger copy of the same response.
    by_message: HashMap<String, UsageSample>,
    /// Usage records without an API message id; each one is a response of its own.
    unkeyed: Vec<UsageSample>,
    invalid: u32,
}

impl Walk {
    fn feed(&mut self, record: &Value) {
        if let Some(uuid) = str_at(record, "/uuid").filter(|uuid| !uuid.is_empty())
            && !self.seen_uuids.insert(uuid.to_owned())
        {
            return;
        }
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        if matches!(kind, "file-history-snapshot" | "progress" | "queue-operation") || is_meta(record) {
            return;
        }
        match kind {
            "user" => {
                if is_prompt(record) {
                    self.prompts = self.prompts.saturating_add(1);
                }
            }
            "attachment" => {
                if queued_human_prompt(record).is_some() {
                    self.prompts = self.prompts.saturating_add(1);
                }
            }
            "assistant" => self.assistant(record),
            _ => {}
        }
    }

    fn turn(&self) -> u32 {
        self.prompts.saturating_sub(1)
    }

    fn assistant(&mut self, record: &Value) {
        let Some(usage) = record.pointer("/message/usage") else { return };
        let timestamp_ms = record.get("timestamp").and_then(value_ms).unwrap_or(0);
        let model = str_at(record, "/message/model").map(str::to_owned);
        let Some(mut sample) = sample(usage, self.turn(), model, timestamp_ms) else {
            self.invalid = self.invalid.saturating_add(1);
            return;
        };
        match str_at(record, "/message/id") {
            Some(id) => match self.by_message.get_mut(id) {
                Some(held) => {
                    if sample.total() > held.total() {
                        sample.turn = held.turn;
                        *held = sample;
                    }
                }
                None => {
                    self.by_message.insert(id.to_owned(), sample);
                }
            },
            None => self.unkeyed.push(sample),
        }
    }

    fn finish(self, session_id: &str) -> UsageReport {
        let mut samples: Vec<UsageSample> =
            self.unkeyed.into_iter().chain(self.by_message.into_values()).collect();
        for sample in &mut samples {
            session_id.clone_into(&mut sample.session_id);
        }
        samples.sort_by_key(|sample| (sample.turn, sample.timestamp_ms));
        let missing_usage_turns = missing_turns(self.prompts, &samples);
        UsageReport { samples, missing_usage_turns, invalid_records: self.invalid }
    }
}

/// A user record that starts a turn: real text, not an interrupt marker or a compacted summary.
fn is_prompt(record: &Value) -> bool {
    if is_interrupt_marker(record) || is_compact_summary(record) {
        return false;
    }
    match record.pointer("/message/content") {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(blocks)) => {
            blocks.iter().any(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        }
        _ => false,
    }
}

/// The usage block of a response, strictly: every count must be present and valid, or the record is invalid.
fn sample(usage: &Value, turn: u32, model: Option<String>, timestamp_ms: i64) -> Option<UsageSample> {
    Some(UsageSample {
        session_id: String::new(),
        turn,
        model,
        input_tokens: count(usage.get("input_tokens"))?,
        output_tokens: count(usage.get("output_tokens"))?,
        cache_read_tokens: count(usage.get("cache_read_input_tokens"))?,
        cache_write_tokens: count(usage.get("cache_creation_input_tokens"))?,
        timestamp_ms,
    })
}
