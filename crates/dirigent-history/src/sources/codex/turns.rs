//! Per-turn usage of one Codex rollout file (PI23).
//!
//! Codex writes `token_count` events whose `total_token_usage` is cumulative for the session. A turn's usage is the
//! difference to the previous event, attributed to the turn in progress. A turn is the ordinal of the
//! `user_message` event that started it. A decrease in any total (a reset or a corrupt line) is counted as an
//! invalid record and does not produce a sample.

use std::path::Path;

use serde_json::Value;

use crate::jsonl;
use crate::timestamp::value_ms;
use crate::usage::{UsageError, UsageReport, UsageSample, count, missing_turns};

/// Reads the per-turn usage of one rollout file. `session_id` labels every sample.
pub(crate) fn turn_samples(path: &Path, session_id: &str) -> Result<UsageReport, UsageError> {
    let mut walk = Walk::default();
    jsonl::read_file(path, |record| walk.feed(&record))?;
    Ok(walk.finish(session_id))
}

/// The cumulative counts of a `total_token_usage` object: uncached input, cached input, output.
#[derive(Clone, Copy, Default)]
struct Cumulative {
    uncached_input: u64,
    cached_input: u64,
    output: u64,
}

#[derive(Default)]
struct Walk {
    prompts: u32,
    model: Option<String>,
    /// The last valid cumulative total, `None` before the first `token_count` event.
    last: Option<Cumulative>,
    samples: Vec<UsageSample>,
    invalid: u32,
}

impl Walk {
    fn feed(&mut self, record: &Value) {
        let kind = record.get("type").and_then(Value::as_str).unwrap_or_default();
        let Some(payload) = record.get("payload") else { return };
        let payload_kind = payload.get("type").and_then(Value::as_str).unwrap_or_default();
        match (kind, payload_kind) {
            ("turn_context", _) => {
                if let Some(model) =
                    payload.get("model").and_then(Value::as_str).filter(|m| !m.trim().is_empty())
                {
                    self.model = Some(model.trim().to_owned());
                }
            }
            ("event_msg", "user_message") => self.prompts = self.prompts.saturating_add(1),
            ("event_msg", "token_count") => {
                let Some(total) = payload.pointer("/info/total_token_usage") else { return };
                let timestamp_ms = record.get("timestamp").and_then(value_ms).unwrap_or(0);
                self.token_count(total, timestamp_ms);
            }
            _ => {}
        }
    }

    fn turn(&self) -> u32 {
        self.prompts.saturating_sub(1)
    }

    fn token_count(&mut self, total: &Value, timestamp_ms: i64) {
        let Some(now) = cumulative(total) else {
            self.invalid = self.invalid.saturating_add(1);
            return;
        };
        let prev = self.last.unwrap_or_default();
        self.last = Some(now);
        let delta = (|| {
            Some(UsageSample {
                session_id: String::new(),
                turn: self.turn(),
                model: self.model.clone(),
                input_tokens: now.uncached_input.checked_sub(prev.uncached_input)?,
                output_tokens: now.output.checked_sub(prev.output)?,
                cache_read_tokens: now.cached_input.checked_sub(prev.cached_input)?,
                cache_write_tokens: 0,
                timestamp_ms,
            })
        })();
        match delta {
            Some(sample) if sample.total() > 0 => self.samples.push(sample),
            Some(_) => {}
            None => self.invalid = self.invalid.saturating_add(1),
        }
    }

    fn finish(mut self, session_id: &str) -> UsageReport {
        for sample in &mut self.samples {
            session_id.clone_into(&mut sample.session_id);
        }
        self.samples.sort_by_key(|sample| (sample.turn, sample.timestamp_ms));
        let missing_usage_turns = missing_turns(self.prompts, &self.samples);
        UsageReport { samples: self.samples, missing_usage_turns, invalid_records: self.invalid }
    }
}

/// A strict read of a `total_token_usage` object. Cached input must not exceed input.
fn cumulative(total: &Value) -> Option<Cumulative> {
    let input = count(total.get("input_tokens"))?;
    let cached_input = count(total.get("cached_input_tokens"))?;
    Some(Cumulative {
        uncached_input: input.checked_sub(cached_input)?,
        cached_input,
        output: count(total.get("output_tokens"))?,
    })
}
