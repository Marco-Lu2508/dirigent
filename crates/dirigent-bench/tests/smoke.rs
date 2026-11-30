//! Smoke test: runs `dirigent-bench --smoke` end to end with tiny sizes and checks that every metric is produced.
//!
//! The run needs the real server binary. It is taken from `DIRIGENT_BENCH_SERVER_BIN`, or else from the `dirigent`
//! binary next to this test's target directory (`cargo test --workspace` builds it). The verdict is not asserted:
//! budgets are meaningless at smoke sizes. Only completion and the metric set are.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use dirigent_bench::report::read_report;

/// Every metric a complete run writes.
const EXPECTED_METRICS: [&str; 9] = [
    "server_cold_start_ms_median",
    "server_cold_start_ms_p95",
    "server_idle_rss_mb",
    "wasm_raw_bytes",
    "wasm_gzip_bytes",
    "event_added_latency_us_p50",
    "event_added_latency_us_p95",
    "event_added_latency_us_p99",
    "transcript_load_ms",
];

/// Locates the server binary: the environment override first, then `dirigent` in the debug profile of the cargo
/// target directory (`CARGO_TARGET_DIR`, or `target` in the workspace).
fn server_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("DIRIGENT_BENCH_SERVER_BIN") {
        return PathBuf::from(path);
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"), PathBuf::from);
    target.join("debug").join(format!("dirigent{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn smoke_run_produces_every_metric_within_five_seconds() {
    let server = server_bin();
    assert!(
        server.exists(),
        "server binary {} is missing; run `cargo build -p dirigent-server --bin dirigent` first",
        server.display()
    );

    let work = tempfile::tempdir().unwrap();
    let ui = work.path().join("ui");
    std::fs::create_dir_all(&ui).unwrap();
    std::fs::write(ui.join("app_bg.wasm"), vec![0u8; 8192]).unwrap();
    let bench_dir = work.path().join("bench");

    let started = Instant::now();
    let out = Command::new(env!("CARGO_BIN_EXE_dirigent-bench"))
        .arg("--smoke")
        .arg("--ui-dist")
        .arg(&ui)
        .arg("--bench-dir")
        .arg(&bench_dir)
        .env("DIRIGENT_BENCH_SERVER_BIN", &server)
        .output()
        .unwrap();
    let elapsed = started.elapsed();

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Exit 0 (all pass) or 1 (a budget or regression failed) are both complete runs. An error is not.
    assert!(out.status.code().is_some_and(|c| c == 0 || c == 1), "bench failed: {stderr}");
    assert!(stdout.contains("Result:"), "no verdict printed: {stdout}");
    assert!(elapsed < Duration::from_secs(5), "smoke run took {elapsed:?}");

    let results: Vec<_> =
        std::fs::read_dir(bench_dir.join("results")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(results.len(), 1, "exactly one result file expected, found {results:?}");
    let report = read_report(&results[0]).unwrap();
    for metric in EXPECTED_METRICS {
        let value = report.metrics.get(metric).unwrap_or_else(|| panic!("metric {metric} missing"));
        assert!(value.is_finite(), "metric {metric} is not a finite number: {value}");
    }
    assert_eq!(report.metrics.len(), EXPECTED_METRICS.len(), "unexpected extra metrics");
}
