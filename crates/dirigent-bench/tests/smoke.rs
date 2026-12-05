//! Smoke test: runs `dirigent-bench --smoke` end to end with tiny sizes and checks that every metric is produced.
//!
//! The run needs the real server binary. It is taken from `DIRIGENT_BENCH_SERVER_BIN`, or else from the `dirigent`
//! binary in the debug profile of the cargo target directory (`cargo test --workspace` builds it). Neither the verdict
//! nor any timing is asserted: budgets are the bench's job, and wall-clock asserts are flaky on CI runners. Only
//! completion, the metric set and finite values are checked.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use dirigent_bench::report::read_report;

/// Every metric a complete run writes.
const EXPECTED_METRICS: [&str; 22] = [
    "server_cold_start_ms_median",
    "server_cold_start_ms_p95",
    "server_first_start_ms_median",
    "server_idle_rss_mb",
    "wasm_raw_bytes",
    "wasm_gzip_bytes",
    "event_added_latency_us_p50",
    "event_added_latency_us_p95",
    "event_added_latency_us_p99",
    "event_burst_per_s",
    "transcript_load_ms",
    "history_index_ms",
    "history_search_hits_mean",
    "history_search_p50_ms",
    "history_search_p95_ms",
    "history_search_p99_ms",
    "diff_render_10k_ms",
    "diff_10k_server_ms",
    "git_status_5k_ms",
    "git_idle_rss_mb",
    "merge3_20k_ms",
    "merge_compose_us_p95",
];

/// Hang guard only, not a performance assertion: a smoke run still going after this long is killed and the test fails.
const HANG_GUARD: Duration = Duration::from_secs(300);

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
fn smoke_run_produces_every_metric() {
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
    let stdout_path = work.path().join("stdout.txt");
    let stderr_path = work.path().join("stderr.txt");

    // Output goes to files, not pipes, so a chatty run cannot block on a full pipe while the guard polls it.
    let mut child = Command::new(env!("CARGO_BIN_EXE_dirigent-bench"))
        .args(["--smoke", "--ui-dist"])
        .arg(&ui)
        .arg("--bench-dir")
        .arg(&bench_dir)
        .env("DIRIGENT_BENCH_SERVER_BIN", &server)
        .stdout(std::fs::File::create(&stdout_path).unwrap())
        .stderr(std::fs::File::create(&stderr_path).unwrap())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + HANG_GUARD;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("smoke run still running after {HANG_GUARD:?}; killed as a hang");
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    let stdout = std::fs::read_to_string(&stdout_path).unwrap();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap();
    // Exit 0 (all pass) or 1 (a budget or regression failed) are both complete runs. An error is not.
    assert!(status.code().is_some_and(|c| c == 0 || c == 1), "bench failed: {stderr}");
    assert!(
        stdout.contains("Result:"),
        "no verdict printed (exit {:?}): stdout={stdout} stderr={stderr}",
        status.code()
    );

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
