//! Per-session, per-turn token usage read from each agent's own records (PI23).
//!
//! A turn is the ordinal (0-based) of the user message that started it; usage before any user message belongs to
//! turn 0. Money rules: a count that is missing, negative, fractional or above [`MAX_COUNT`] makes its record
//! invalid. The record is skipped and counted in [`UsageReport::invalid_records`], never read as zero. A turn with
//! no usage record is listed in [`UsageReport::missing_usage_turns`]. Sums are checked and fail with
//! [`UsageError::Overflow`] instead of wrapping or saturating.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::error::HistoryError;
use crate::sources;

/// The largest count accepted from an agent record. Larger values are treated as corrupt, not summed.
pub const MAX_COUNT: u64 = 1 << 53;

/// The agent families that have per-turn usage records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageFamily {
    /// Claude Code.
    Claude,
    /// Codex CLI.
    Codex,
    /// Gemini CLI.
    Gemini,
    /// Hermes keeps usage only as per-session totals in its `sessions` table.
    Hermes,
}

/// Token usage of one model request, attributed to one turn of one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSample {
    /// The native id of the session.
    pub session_id: String,
    /// The 0-based ordinal of the user message that started the turn.
    pub turn: u32,
    /// The model that answered, when the record names one.
    pub model: Option<String>,
    /// Prompt tokens that were not served from the cache.
    pub input_tokens: u64,
    /// Generated tokens.
    pub output_tokens: u64,
    /// Prompt tokens served from the cache.
    pub cache_read_tokens: u64,
    /// Prompt tokens written to the cache.
    pub cache_write_tokens: u64,
    /// When the record was written, milliseconds since the Unix epoch (0 when unknown).
    pub timestamp_ms: i64,
}

impl UsageSample {
    /// Every counted token of this sample. Cannot overflow: each count is at most [`MAX_COUNT`].
    #[must_use]
    pub fn total(&self) -> u64 {
        self.input_tokens + self.output_tokens + self.cache_read_tokens + self.cache_write_tokens
    }
}

/// What one session's records yield per turn.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsageReport {
    /// One sample per usage record, ordered by turn and time.
    pub samples: Vec<UsageSample>,
    /// Turns (ordinals) that have no usage record. Their tokens are zero, never estimated.
    pub missing_usage_turns: Vec<u32>,
    /// Records skipped because a count was missing, negative, fractional or absurd, or a file line did not parse.
    pub invalid_records: u32,
}

/// Why per-turn usage could not be produced.
#[derive(Debug, thiserror::Error)]
pub enum UsageError {
    /// The agent family does not record usage per turn.
    #[error("per-turn usage is not recorded by {0:?}")]
    Unsupported(UsageFamily),
    /// A sum does not fit in `u64`.
    #[error("token sum overflows u64")]
    Overflow,
    /// The agent's file could not be read.
    #[error(transparent)]
    History(#[from] HistoryError),
}

/// Sums of the four counts over a set of samples.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    /// Sum of `input_tokens`.
    pub input_tokens: u64,
    /// Sum of `output_tokens`.
    pub output_tokens: u64,
    /// Sum of `cache_read_tokens`.
    pub cache_read_tokens: u64,
    /// Sum of `cache_write_tokens`.
    pub cache_write_tokens: u64,
}

/// Adds the samples field by field with checked arithmetic.
///
/// # Errors
///
/// [`UsageError::Overflow`] when any field sum does not fit in `u64`.
pub fn sum_checked<'a>(samples: impl IntoIterator<Item = &'a UsageSample>) -> Result<Totals, UsageError> {
    let mut totals = Totals::default();
    for sample in samples {
        totals.input_tokens = checked(totals.input_tokens, sample.input_tokens)?;
        totals.output_tokens = checked(totals.output_tokens, sample.output_tokens)?;
        totals.cache_read_tokens = checked(totals.cache_read_tokens, sample.cache_read_tokens)?;
        totals.cache_write_tokens = checked(totals.cache_write_tokens, sample.cache_write_tokens)?;
    }
    Ok(totals)
}

fn checked(sum: u64, add: u64) -> Result<u64, UsageError> {
    sum.checked_add(add).ok_or(UsageError::Overflow)
}

/// Reads the per-turn usage of one session file of `family`.
///
/// # Errors
///
/// [`UsageError::Unsupported`] for Hermes, [`UsageError::History`] when the file cannot be read.
pub fn usage_samples(family: UsageFamily, path: &Path, session_id: &str) -> Result<UsageReport, UsageError> {
    match family {
        UsageFamily::Claude => sources::claude::turns::turn_samples(path, session_id),
        UsageFamily::Codex => sources::codex::turns::turn_samples(path, session_id),
        UsageFamily::Gemini => sources::gemini::turns::turn_samples(path, session_id),
        UsageFamily::Hermes => Err(UsageError::Unsupported(UsageFamily::Hermes)),
    }
}

/// A usage sample from the agent record and the same turn as the transcript recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discrepancy {
    /// The session the turn belongs to.
    pub session_id: String,
    /// The turn ordinal.
    pub turn: u32,
    /// Total tokens of the agent record.
    pub agent_total: u64,
    /// Total tokens of the transcript's usage event.
    pub transcript_total: u64,
}

/// The merged samples of a driven session and the turns where the two sources disagree.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Reconciled {
    /// One sample per (session, turn). Where both sources have a turn, the agent record is kept, never summed.
    pub samples: Vec<UsageSample>,
    /// Turns where both sources have a record and the totals differ.
    pub discrepancies: Vec<Discrepancy>,
}

/// Merges the agent's records with the transcript's usage events, keyed by (session id, turn).
#[must_use]
pub fn reconcile_driven(agent: Vec<UsageSample>, transcript: Vec<UsageSample>) -> Reconciled {
    let mut by_key: BTreeMap<(String, u32), (Option<UsageSample>, Option<UsageSample>)> = BTreeMap::new();
    for sample in agent {
        let key = (sample.session_id.clone(), sample.turn);
        by_key.entry(key).or_default().0 = Some(sample);
    }
    for sample in transcript {
        let key = (sample.session_id.clone(), sample.turn);
        by_key.entry(key).or_default().1 = Some(sample);
    }
    let mut out = Reconciled::default();
    for ((session_id, turn), (agent, transcript)) in by_key {
        match (agent, transcript) {
            (Some(agent), Some(transcript)) => {
                if agent.total() != transcript.total() {
                    out.discrepancies.push(Discrepancy {
                        session_id,
                        turn,
                        agent_total: agent.total(),
                        transcript_total: transcript.total(),
                    });
                }
                out.samples.push(agent);
            }
            (Some(one), None) | (None, Some(one)) => out.samples.push(one),
            (None, None) => {}
        }
    }
    out
}

/// The turns (ordinals) in `0..turns` that no sample covers, where `turns` is the number of user messages, or one
/// more than the last turn that has a sample.
pub(crate) fn missing_turns(user_turns: u32, samples: &[UsageSample]) -> Vec<u32> {
    let seen: BTreeSet<u32> = samples.iter().map(|sample| sample.turn).collect();
    let covered = seen.iter().next_back().map_or(0, |last| last.saturating_add(1));
    let turns = user_turns.max(covered);
    (0..turns).filter(|turn| !seen.contains(turn)).collect()
}

/// A count that must be present: a JSON integer in `0..=MAX_COUNT`. Anything else is `None`.
pub(crate) fn count(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|n| *n <= MAX_COUNT)
}
