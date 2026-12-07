//! Budget gate of the scheduling cases (CS14). The documented budgets in `docs/ARCHITECTURE.md` section 7 and
//! `docs/plans/P3-sched.md` section 7 must equal the constants of `dirigent_bench::cases::sched`, and each case must run
//! on its generated fixture within a generous test bound. The tight limits are enforced by `cargo run -p dirigent-bench --
//! <case>` on an idle machine; these tests only print the measured numbers.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::print_stdout)]

use std::path::PathBuf;

use dirigent_bench::cases::sched::{
    CRON_EXPRESSIONS, IDLE_RSS_LIMIT_MB, TICK_AUTOMATIONS, TICK_LIMIT_MS, ZONES, cron_fixture_lines, now,
    run_cron, run_idle_rss, run_tick,
};

/// Generous bound for the test runs in milliseconds (debug build, shared runner).
const TEST_BOUND_MS: f64 = 60_000.0;

fn repo_file(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{} must exist: {err}", path.display()))
}

/// The text of `docs/ARCHITECTURE.md` section 7, from its heading to the next one.
fn architecture_section_7() -> String {
    let doc = repo_file("docs/ARCHITECTURE.md");
    let start = doc.find("## 7. Performance budgets").expect("section 7 heading");
    let rest = &doc[start..];
    let end = rest[3..].find("\n## ").map_or(rest.len(), |offset| offset + 3);
    rest[..end].to_owned()
}

#[test]
fn documented_budgets_equal_the_code_constants() {
    let plan = repo_file("docs/plans/P3-sched.md");
    assert!(plan.contains("p95 under 5 ms"), "P3-sched.md must state the tick budget");
    assert!(
        plan.contains("`cron_next_after` (10,000 expressions)"),
        "P3-sched.md must state the cron case size"
    );
    assert_eq!(TICK_LIMIT_MS, 5.0, "tick limit must equal the documented 5 ms");
    assert_eq!(TICK_AUTOMATIONS, 1_000, "tick fixture must equal the documented 1,000 automations");
    assert_eq!(CRON_EXPRESSIONS, 10_000, "cron fixture must equal the documented 10,000 expressions");
    assert_eq!(IDLE_RSS_LIMIT_MB, 60.0, "idle RSS limit must equal the documented 60 MB");
}

#[test]
fn architecture_section_7_lists_the_three_new_cases() {
    let section = architecture_section_7();
    for case in ["sched_tick_1000_automations", "cron_next_after", "sched_idle_rss"] {
        assert!(section.contains(case), "ARCHITECTURE.md section 7 must list `{case}`");
    }
    assert!(section.contains("10 %"), "ARCHITECTURE.md section 7 must state the 10 % regression gate");
    assert!(section.contains("< 5 ms"), "ARCHITECTURE.md section 7 must state the tick budget");
}

#[tokio::test]
async fn tick_over_one_thousand_automations_runs_within_the_test_bound() {
    let outcome = run_tick().await.expect("tick case must run");
    println!(
        "sched_tick_1000_automations: {} ticks, p95 {:.3} ms, median {:.3} ms",
        outcome.samples, outcome.p95_ms, outcome.median_ms
    );
    assert!(outcome.p95_ms < TEST_BOUND_MS, "tick p95 {} ms exceeds the test bound", outcome.p95_ms);
}

#[test]
fn cron_fixture_pass_runs_within_the_test_bound() {
    let outcome = run_cron().expect("cron case must run");
    println!(
        "cron_next_after: median pass {:.3} ms over {} expressions",
        outcome.total_ms, outcome.expressions
    );
    assert_eq!(outcome.expressions, CRON_EXPRESSIONS);
    assert!(outcome.total_ms < TEST_BOUND_MS, "cron pass {} ms exceeds the test bound", outcome.total_ms);
    assert!(outcome.found > 0, "at least one fixture row must yield a next instant");
}

#[test]
fn cron_fixture_is_extended_by_repetition_over_varied_zones() {
    let lines = cron_fixture_lines();
    assert!(lines.len() >= 2, "the fixture must have rows");
    assert_eq!(ZONES.len(), 5, "five zones are cycled");
    assert_ne!(ZONES[0], ZONES[1], "zones must vary");
    assert_eq!(now().to_rfc3339(), "2026-12-07T00:00:00+00:00", "fixture instant is fixed");
}

#[tokio::test]
async fn idle_scheduler_with_zero_automations_stays_under_the_rss_bound() {
    let outcome = run_idle_rss().await.expect("idle case must run");
    println!("sched_idle_rss: RSS {:?} MB", outcome.rss_mb);
    if let Some(mb) = outcome.rss_mb {
        assert!(mb < IDLE_RSS_LIMIT_MB, "idle RSS {mb} MB exceeds {IDLE_RSS_LIMIT_MB} MB");
    }
}
