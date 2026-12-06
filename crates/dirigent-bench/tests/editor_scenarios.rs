//! Tests of the ED-B scenario scaffold: the registry order, the budget values of P2-editor-2 section 7, and the
//! determinism of the synthetic Rust source generator.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::float_cmp)]

use dirigent_bench::editor::{
    ED_B1_KEYSTROKE, ED_B2_ROPE_LOAD, ED_B3_FINDER, ED_B4_FIRST_BATCH, ED_B4_LAST_BATCH, SCENARIOS,
    gen_rust_source,
};

/// Test 1: the registry lists ED-B1..ED-B4 in order, and each budget equals its section 7 value.
#[test]
fn registry_lists_four_scenarios_with_section_7_budgets() {
    let ids: Vec<&str> = SCENARIOS.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["ED-B1", "ED-B2", "ED-B3", "ED-B4"]);

    assert_eq!(SCENARIOS[0].budgets, &[ED_B1_KEYSTROKE]);
    assert_eq!(ED_B1_KEYSTROKE.limit, 8.0, "ED-B1 must be < 8 ms (p95)");

    assert_eq!(SCENARIOS[1].budgets, &[ED_B2_ROPE_LOAD]);
    assert_eq!(ED_B2_ROPE_LOAD.limit, 100.0, "ED-B2 must be < 100 ms");

    assert_eq!(SCENARIOS[2].budgets, &[ED_B3_FINDER]);
    assert_eq!(ED_B3_FINDER.limit, 50.0, "ED-B3 must be < 50 ms (p95)");

    assert_eq!(SCENARIOS[3].budgets, &[ED_B4_FIRST_BATCH, ED_B4_LAST_BATCH]);
    assert_eq!(ED_B4_FIRST_BATCH.limit, 150.0, "ED-B4 first batch must be < 150 ms");
    assert_eq!(ED_B4_LAST_BATCH.limit, 1_000.0, "ED-B4 last batch p95 must be < 1,000 ms");

    assert!(SCENARIOS.iter().all(|s| !s.runnable), "ED27 declares scenarios; ED29 runs them");
}

/// Test 2: the same seed gives identical bytes on every call; a different seed gives different bytes.
/// The bytes are compared directly instead of by SHA-256: the full comparison is stricter than a digest match.
#[test]
fn generator_is_deterministic_per_seed() {
    let first = gen_rust_source(50_000, 7);
    let second = gen_rust_source(50_000, 7);
    assert_eq!(first.as_bytes(), second.as_bytes());

    let other = gen_rust_source(50_000, 8);
    assert_ne!(first, other);
}

/// Test 3: 50,000 lines give exactly 50,000 newline-terminated lines, and no trailing partial line.
#[test]
fn generator_emits_exactly_the_requested_line_count() {
    let text = gen_rust_source(50_000, 7);
    assert_eq!(text.bytes().filter(|&b| b == b'\n').count(), 50_000);
    assert!(text.ends_with('\n'));
    assert_eq!(text.lines().count(), 50_000);
}
