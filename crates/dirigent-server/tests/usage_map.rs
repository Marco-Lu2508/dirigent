//! PI24 end to end: the per-turn usage of a synthetic Claude session fixture (PI23) is written as daily rows through the
//! store API and read back by the summary route's totals.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]

use std::path::PathBuf;

use dirigent_history::usage::{UsageFamily, sum_checked, usage_samples};
use dirigent_server::usage_map::{SessionUsageContext, write_session_usage};
use dirigent_store::Store;
use dirigent_types::UsageQuery;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dirigent-history/tests/fixtures/usage").join(name)
}

#[test]
fn claude_fixture_turns_land_in_usage_daily_with_the_fixture_totals() {
    let report =
        usage_samples(UsageFamily::Claude, &fixture("claude/session.jsonl"), "session").expect("read");
    let totals = sum_checked(&report.samples).expect("sum");
    let store = Store::open_in_memory().expect("store");
    let ctx = SessionUsageContext {
        project: "proj".to_owned(),
        agent: "claude".to_owned(),
        session: "session".to_owned(),
    };
    write_session_usage(&store, &ctx, &report.samples).expect("write");
    let query =
        UsageQuery { from_day: "2026-03-01".to_owned(), to_day: "2026-03-31".to_owned(), group: None };
    let summary = store.usage_summary(&query).expect("summary");
    assert_eq!(summary.totals.input, totals.input_tokens);
    assert_eq!(summary.totals.output, totals.output_tokens);
    assert_eq!(summary.totals.cache_read, totals.cache_read_tokens);
    assert_eq!(summary.totals.cache_write, totals.cache_write_tokens);
    assert_eq!(summary.totals.input, 18);
    assert_eq!(summary.totals.cache_read, 100);
}

#[test]
fn rewriting_a_session_replaces_its_rows_and_never_double_counts() {
    let report =
        usage_samples(UsageFamily::Claude, &fixture("claude/session.jsonl"), "session").expect("read");
    let store = Store::open_in_memory().expect("store");
    let ctx = SessionUsageContext {
        project: "proj".to_owned(),
        agent: "claude".to_owned(),
        session: "session".to_owned(),
    };
    write_session_usage(&store, &ctx, &report.samples).expect("first write");
    write_session_usage(&store, &ctx, &report.samples).expect("second write");
    let query =
        UsageQuery { from_day: "2026-03-01".to_owned(), to_day: "2026-03-31".to_owned(), group: None };
    let summary = store.usage_summary(&query).expect("summary");
    assert_eq!(summary.totals.input, 18, "a re-import replaces the rows");
}
