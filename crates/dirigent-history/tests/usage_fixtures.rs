//! PI23 acceptance tests: per-turn usage read from each agent's own records, with synthetic fixtures only.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;

use dirigent_history::usage::{
    MAX_COUNT, UsageError, UsageFamily, UsageSample, reconcile_driven, sum_checked, usage_samples,
};
use serde_json::Value;

fn fixture(family: &str, name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/usage").join(family).join(name)
}

fn expected(family: &str) -> Value {
    let text = std::fs::read_to_string(fixture(family, "expected.json")).expect("expected.json");
    serde_json::from_str(&text).expect("expected.json parses")
}

fn sample(turn: u32, input: u64) -> UsageSample {
    UsageSample {
        session_id: "s".to_owned(),
        turn,
        model: None,
        input_tokens: input,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        timestamp_ms: 0,
    }
}

/// Test 1: the four sums and the per-family report match the hand-computed `expected.json`.
fn check_family(family: UsageFamily, dir: &str, file: &str) {
    let report = usage_samples(family, &fixture(dir, file), "fixture-session").expect("usage read");
    let want = expected(dir);
    let totals = sum_checked(&report.samples).expect("no overflow");
    assert_eq!(totals.input_tokens, want["input_tokens"].as_u64().unwrap(), "{dir} input");
    assert_eq!(totals.output_tokens, want["output_tokens"].as_u64().unwrap(), "{dir} output");
    assert_eq!(totals.cache_read_tokens, want["cache_read_tokens"].as_u64().unwrap(), "{dir} cache_read");
    assert_eq!(totals.cache_write_tokens, want["cache_write_tokens"].as_u64().unwrap(), "{dir} cache_write");
    assert_eq!(u64::from(report.invalid_records), want["invalid_records"].as_u64().unwrap(), "{dir} invalid");
    let missing: Vec<u64> = report.missing_usage_turns.iter().map(|t| u64::from(*t)).collect();
    let want_missing: Vec<u64> =
        want["missing_usage_turns"].as_array().unwrap().iter().map(|t| t.as_u64().unwrap()).collect();
    assert_eq!(missing, want_missing, "{dir} missing turns");
}

#[test]
fn claude_fixture_totals_match_expected() {
    check_family(UsageFamily::Claude, "claude", "session.jsonl");
}

#[test]
fn codex_fixture_totals_match_expected() {
    check_family(UsageFamily::Codex, "codex", "session.jsonl");
}

#[test]
fn gemini_fixture_totals_match_expected() {
    check_family(UsageFamily::Gemini, "gemini", "session-usage.json");
}

/// Test 2: a driven session whose transcript and agent record disagree by one token reports the difference and
/// keeps one sample, the agent's, for that turn.
#[test]
fn driven_disagreement_is_reported_not_summed() {
    let merged = reconcile_driven(vec![sample(0, 101)], vec![sample(0, 100)]);
    assert_eq!(merged.discrepancies.len(), 1);
    assert_eq!(merged.discrepancies[0].agent_total, 101);
    assert_eq!(merged.discrepancies[0].transcript_total, 100);
    assert_eq!(merged.samples.len(), 1);
    assert_eq!(merged.samples[0].input_tokens, 101);
}

#[test]
fn driven_agreement_has_no_discrepancy() {
    let merged = reconcile_driven(vec![sample(0, 7)], vec![sample(0, 7)]);
    assert_eq!(merged.discrepancies.len(), 0);
    assert_eq!(merged.samples.len(), 1);
}

/// Test 3: a turn with no usage record is listed as missing and contributes no tokens.
#[test]
fn turn_without_usage_is_listed_and_zero() {
    let report =
        usage_samples(UsageFamily::Codex, &fixture("codex", "session.jsonl"), "fixture-session").unwrap();
    assert_eq!(report.missing_usage_turns, vec![2]);
    assert!(report.samples.iter().all(|s| s.turn != 2));
}

/// Money rule: sums are checked. 4096 samples of `MAX_COUNT` add up past `u64::MAX`, so they must error.
#[test]
fn sum_overflow_is_an_error_not_a_wrap() {
    let samples: Vec<UsageSample> = (0..4096).map(|_| sample(0, MAX_COUNT)).collect();
    assert!(matches!(sum_checked(&samples), Err(UsageError::Overflow)));
}

/// Money rule: an empty file is an empty report, not a failure and not zero-filled turns.
#[test]
fn empty_claude_file_has_no_turns() {
    let report =
        usage_samples(UsageFamily::Claude, &fixture("claude", "empty.jsonl"), "fixture-session").unwrap();
    assert_eq!(report.samples.len(), 0);
    assert_eq!(report.missing_usage_turns.len(), 0);
    assert_eq!(report.invalid_records, 0);
}

/// Hermes records usage only as session totals, so it reports `Unsupported` instead of a fake per-turn split.
#[test]
fn hermes_is_unsupported_per_turn() {
    let result = usage_samples(UsageFamily::Hermes, &fixture("claude", "empty.jsonl"), "fixture-session");
    assert!(matches!(result, Err(UsageError::Unsupported(UsageFamily::Hermes))));
}
