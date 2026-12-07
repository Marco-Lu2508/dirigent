//! Smoke test of the orchestration benchmarks (CO12): both benches run with 10 iterations through the real service.
//!
//! Asserts the report SHAPE only: both named rows, their sample counts and finite percentiles. The timing is printed,
//! not asserted against the targets (those are the job of `orch --check`). The one timing bound is generous and only
//! guards against a hang: a debug build on a loaded host is far slower than the 150 ms and 16 ms targets.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::time::Duration;

use dirigent_bench::orch_bench;
use dirigent_bench::report::{orch_metrics, render_orch};

/// Upper bound on any p95 in a smoke run, in milliseconds. Guards against hangs only, not performance.
const HANG_BOUND_MS: f64 = 10_000.0;

#[tokio::test(flavor = "multi_thread")]
async fn orch_benches_report_both_rows_with_ten_iterations() {
    let rows = orch_bench::run_all(Some(10), Duration::ZERO).await.expect("orch benches run");
    print!("{}", render_orch(&rows));

    let names: Vec<&str> = rows.iter().map(|r| r.name).collect();
    assert_eq!(names, ["dispatch", "progress_path"]);
    for row in &rows {
        assert_eq!(row.samples, 10, "{} sample count", row.name);
        assert!(row.p50_ms.is_finite() && row.p50_ms >= 0.0, "{} p50 {}", row.name, row.p50_ms);
        assert!(row.p95_ms.is_finite() && row.p95_ms >= row.p50_ms, "{} p95 {}", row.name, row.p95_ms);
        assert!(row.p95_ms < HANG_BOUND_MS, "{} p95 {} ms looks like a hang", row.name, row.p95_ms);
    }

    let metrics = orch_metrics(&rows);
    assert_eq!(metrics.len(), 4, "two rows, p50 and p95 each");
    for key in [
        "orch_dispatch_p50_ms",
        "orch_dispatch_p95_ms",
        "orch_progress_path_p50_ms",
        "orch_progress_path_p95_ms",
    ] {
        assert!(metrics.contains_key(key), "missing metric {key}");
    }
}
