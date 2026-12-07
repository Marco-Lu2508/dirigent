//! Budget check of the document preview. The numbers written in `docs/platform/documents.md` section 6 must equal the
//! limits of the `docs_preview` case, and the case must run on the generated fixture within a generous test bound.
//!
//! The 2 s and 150 MB budgets are enforced by `cargo run -p dirigent-bench -- docs_preview` on an idle machine. This
//! test only prints the measured numbers and checks [`TEST_BOUND_MS`], which is 60 s on purpose: debug builds on
//! shared CI runners must never flake on it.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::print_stdout)]

use std::path::PathBuf;

use dirigent_bench::cases::docs_preview::{self, FIXTURE_BYTES, LIMIT_MS, LIMIT_RSS_MB, Outcome};

/// Generous bound for the test run in milliseconds (debug build, shared runner).
const TEST_BOUND_MS: f64 = 60_000.0;

fn documents_md() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/platform/documents.md");
    std::fs::read_to_string(&path).expect("docs/platform/documents.md must exist")
}

#[test]
fn documented_budget_matches_the_case_limits() {
    let doc = documents_md();
    assert!(doc.contains("under 2 s"), "documents.md must state the 2 s wall time budget");
    assert!(doc.contains("RSS under 150 MB"), "documents.md must state the 150 MB RSS budget");
    assert_eq!(LIMIT_MS, 2_000.0, "case time limit must equal the documented 2 s");
    assert_eq!(LIMIT_RSS_MB, 150.0, "case RSS limit must equal the documented 150 MB");
}

#[test]
fn docx_preview_runs_on_the_generated_fixture_within_the_test_bound() {
    let outcome = docs_preview::run().expect("docs_preview case must run");
    print!("{}", docs_preview::render(&outcome));
    assert!(
        outcome.fixture_bytes <= FIXTURE_BYTES && outcome.fixture_bytes + 64 * 1024 >= FIXTURE_BYTES,
        "fixture must be within 64 KiB below 10 MiB, got {} bytes",
        outcome.fixture_bytes
    );
    assert!(outcome.median_ms < TEST_BOUND_MS, "median {} ms exceeds the test bound", outcome.median_ms);
}

#[test]
fn fixture_is_deterministic_for_a_size() {
    let first = docs_preview::fixture(1024 * 1024).expect("fixture");
    let second = docs_preview::fixture(1024 * 1024).expect("fixture");
    assert_eq!(first, second);
}

#[test]
fn verdict_needs_both_limits_strictly_met() {
    let ok = Outcome { median_ms: 1_999.0, rss_mb: Some(149.9), fixture_bytes: FIXTURE_BYTES };
    assert!(ok.pass());
    let slow = Outcome { median_ms: 2_000.0, rss_mb: Some(10.0), fixture_bytes: FIXTURE_BYTES };
    assert!(!slow.pass(), "a time equal to the limit is a fail");
    let fat = Outcome { median_ms: 10.0, rss_mb: Some(150.0), fixture_bytes: FIXTURE_BYTES };
    assert!(!fat.pass(), "an RSS equal to the limit is a fail");
    let unknown = Outcome { median_ms: 10.0, rss_mb: None, fixture_bytes: FIXTURE_BYTES };
    assert!(!unknown.pass(), "an unmeasured RSS is a fail");
}
