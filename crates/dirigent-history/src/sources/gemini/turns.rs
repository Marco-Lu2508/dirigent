//! Per-turn usage of one Gemini CLI chat (PI23).
//!
//! Each `gemini` reply carries its own `tokens` block. A turn is the ordinal of the `user` message that started it.
//! A `tokens` block with a missing or invalid count makes the reply invalid. A reply without a `tokens` block has
//! no usage record, so its turn is listed as missing.

use std::path::Path;

use serde_json::Value;

use super::store;
use crate::timestamp::value_ms;
use crate::usage::{UsageError, UsageReport, UsageSample, count, missing_turns};

/// Reads the per-turn usage of one chat file. `session_id` labels every sample.
pub(crate) fn turn_samples(path: &Path, session_id: &str) -> Result<UsageReport, UsageError> {
    let chat = store::read(path)?;
    let mut samples = Vec::new();
    let mut invalid = chat.skipped;
    let mut prompts: u32 = 0;
    for message in &chat.messages {
        match message.get("type").and_then(Value::as_str).unwrap_or_default() {
            "user" => prompts = prompts.saturating_add(1),
            "gemini" | "assistant" | "model" => {
                let Some(tokens) = message.get("tokens") else { continue };
                let turn = prompts.saturating_sub(1);
                let timestamp_ms = message.get("timestamp").and_then(value_ms).unwrap_or(0);
                let model = message.get("model").and_then(Value::as_str).map(str::to_owned);
                match sample(tokens, turn, model, timestamp_ms, session_id) {
                    Some(sample) => samples.push(sample),
                    None => invalid = invalid.saturating_add(1),
                }
            }
            _ => {}
        }
    }
    samples.sort_by_key(|sample| (sample.turn, sample.timestamp_ms));
    let missing_usage_turns = missing_turns(prompts, &samples);
    Ok(UsageReport { samples, missing_usage_turns, invalid_records: invalid })
}

/// Gemini's `tokens` block in disjoint buckets: `input` includes the cached tokens, `output` excludes thoughts and
/// tool prompts. Every field must be present and valid; no field is read as zero.
fn sample(
    tokens: &Value,
    turn: u32,
    model: Option<String>,
    timestamp_ms: i64,
    session_id: &str,
) -> Option<UsageSample> {
    let input = count(tokens.get("input"))?;
    let cached = count(tokens.get("cached"))?;
    let output = count(tokens.get("output"))?
        .checked_add(count(tokens.get("thoughts"))?)?
        .checked_add(count(tokens.get("tool"))?)?;
    Some(UsageSample {
        session_id: session_id.to_owned(),
        turn,
        model,
        input_tokens: input.checked_sub(cached)?,
        output_tokens: output,
        cache_read_tokens: cached,
        cache_write_tokens: 0,
        timestamp_ms,
    })
}
