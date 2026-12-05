//! Tests of the P2 git benchmarks (GIT33): the smoke run of the new metrics, the diff budget checks, the generators'
//! determinism and the bounded row window that the 10,000-line render budget relies on.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use dirigent_bench::budget::{BUDGETS, check_budgets};
use dirigent_bench::{diff_render, git_server, merge_bench};
use dirigent_diff::layout::{RowView, row_count, window_rows};
use dirigent_types::{DiffViewMode, FileDiff};

/// The metrics a smoke run of the git benchmarks produces.
const GIT_METRICS: [&str; 6] = [
    "diff_render_10k_ms",
    "diff_10k_server_ms",
    "git_status_5k_ms",
    "git_idle_rss_mb",
    "merge3_20k_ms",
    "merge_compose_us_p95",
];

/// Hang guard only: the smoke run of the git benchmarks is expected well under this.
const SMOKE_GUARD: Duration = Duration::from_secs(60);

/// Test 1: the smoke variant returns every new key, each finite and positive, in under 60 s.
#[tokio::test]
async fn smoke_returns_every_git_metric_quickly() {
    let began = Instant::now();
    let mut metrics: BTreeMap<String, f64> = BTreeMap::new();
    metrics.extend(diff_render::run(true).unwrap());
    metrics.extend(git_server::run(true).await.unwrap());
    metrics.extend(merge_bench::run(true).unwrap());
    assert!(began.elapsed() < SMOKE_GUARD, "smoke run took {:?}", began.elapsed());
    for key in GIT_METRICS {
        let value = metrics.get(key).copied().unwrap_or_else(|| panic!("missing metric {key}"));
        assert!(value.is_finite() && value > 0.0, "{key} = {value}");
    }
}

/// Test 2: all eight budgets under their limits pass; `diff_render_10k_ms` at exactly 100 fails (strict); a missing
/// new metric fails.
#[test]
fn diff_budgets_are_strict_and_missing_fails() {
    assert_eq!(BUDGETS.len(), 8);
    let mut under: BTreeMap<String, f64> = BTreeMap::new();
    for b in BUDGETS {
        under.insert(b.metric.to_owned(), b.limit - 0.1);
    }
    assert!(check_budgets(&under).iter().all(|r| r.pass));

    under.insert("diff_render_10k_ms".to_owned(), 100.0);
    let results = check_budgets(&under);
    let render = results.iter().find(|r| r.metric == "diff_render_10k_ms").unwrap();
    assert!(!render.pass, "exactly 100 ms must fail (strict)");

    under.remove("diff_10k_server_ms");
    let results = check_budgets(&under);
    let server = results.iter().find(|r| r.metric == "diff_10k_server_ms").unwrap();
    assert!(server.value.is_none() && !server.pass);
}

/// Test 4: the generator is deterministic: two runs produce byte-identical JSON.
#[test]
fn generated_diff_is_byte_identical_across_runs() {
    let a = serde_json::to_string(&diff_render::generate(diff_render::FULL)).unwrap();
    let b = serde_json::to_string(&diff_render::generate(diff_render::FULL)).unwrap();
    assert_eq!(a, b);
    assert_eq!(diff_render::generate(diff_render::FULL).hunks.len(), diff_render::FULL.hunks);
}

/// The rows the viewer mounts for the window starting at `first`: the 80 rows of the layout function.
fn visible(file: &FileDiff, mode: DiffViewMode, first: usize) -> Vec<RowView> {
    window_rows(file, mode, first, 80, true)
}

/// Test 5 (the row rule): the viewer mounts at most 80 rows, at the top and in the middle of the 10,000-line diff.
/// Deliberate break: `visible` builds every row of the file (`window_rows(file, mode, 0, row_count, true)`); the
/// assertions below must then fail.
#[test]
fn window_builds_at_most_eighty_rows() {
    let file = diff_render::generate(diff_render::FULL);
    for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
        let total = row_count(&file, mode);
        assert!(total > 80, "{mode:?}: the diff has only {total} rows, the bound would prove nothing");
        let first = visible(&file, mode, 0);
        assert!(first.len() <= 80, "{mode:?}: {} rows at the top", first.len());
        let mid = visible(&file, mode, total / 2);
        assert!(mid.len() <= 80, "{mode:?}: {} rows in the middle", mid.len());
    }
}

/// The merge generator is deterministic too.
#[test]
fn generated_merge_variants_are_identical_across_runs() {
    let a = merge_bench::generate(2_000, 10);
    let b = merge_bench::generate(2_000, 10);
    assert_eq!(a, b);
    assert_ne!(a.ours, a.theirs);
}
