//! `dirigent-bench`: measures the P0 budgets, writes a result file and compares it with the baseline.

// The CLI's job is to print the report; the workspace denies `print_stdout` for library code only.
#![allow(clippy::print_stdout)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use dirigent_bench::cold_start::{self, ServerLaunch};
use dirigent_bench::diff_render;
use dirigent_bench::git_server;
use dirigent_bench::history_search;
use dirigent_bench::latency;
use dirigent_bench::latency_driver::LatencyDriver;
use dirigent_bench::merge_bench;
use dirigent_bench::orch_bench;
use dirigent_bench::report::{self, Report};
use dirigent_bench::stats;
use dirigent_bench::transcript;
use dirigent_bench::wasm;

/// Options of the benchmark run.
#[derive(Debug, Parser)]
#[command(name = "dirigent-bench", version, about = "Measure the P0 performance budgets")]
#[allow(clippy::struct_excessive_bools, reason = "independent command-line switches")]
struct Args {
    /// Run one named case instead of the full P0 suite (for example `docs_preview`).
    case: Option<String>,
    /// Release server binary. Defaults to `dirigent` in the cargo target directory.
    #[arg(long, env = "DIRIGENT_BENCH_SERVER_BIN")]
    server_bin: Option<PathBuf>,
    /// The built UI directory holding the `.wasm` file.
    #[arg(long, default_value = "crates/dirigent-ui/dist")]
    ui_dist: PathBuf,
    /// Directory for result files and the baseline.
    #[arg(long, default_value = "bench")]
    bench_dir: PathBuf,
    /// Store this run as the baseline (`bench/baseline.json`) instead of comparing with it.
    #[arg(long)]
    write_baseline: bool,
    /// Tiny sizes and few runs, for the smoke test. Results are not meaningful.
    #[arg(long)]
    smoke: bool,
    /// Start the measured servers with the cross-agent history off (`DIRIGENT_HISTORY=0`), to compare.
    #[arg(long)]
    no_history: bool,
    /// Exit 1 when a budget fails too. By default only regressions against an existing baseline exit 1.
    #[arg(long)]
    strict_budgets: bool,
    /// Sessions in the history search corpus. Defaults to 100,000 in a full run and 1,000 with `--smoke`.
    #[arg(long)]
    history_sessions: Option<usize>,
}

/// Measurement sizes of one run.
#[derive(Debug, Clone, Copy)]
struct Plan {
    cold_warmup: usize,
    cold_runs: usize,
    first_runs: usize,
    rss_wait: Duration,
    latency: latency::Sizes,
    transcript_bytes: usize,
    transcript_warmup: usize,
    transcript_runs: usize,
    history_sessions: usize,
}

impl Plan {
    /// The plan of a real run: 10 restarts after 2 warm-ups, 1,000 paced latency samples, 10 MiB transcript, 5 runs,
    /// and the 100,000-session history corpus.
    const FULL: Self = Self {
        cold_warmup: 2,
        cold_runs: 10,
        first_runs: 5,
        rss_wait: Duration::from_secs(2),
        latency: latency::Sizes::FULL,
        transcript_bytes: transcript::TARGET_BYTES,
        transcript_warmup: 1,
        transcript_runs: 5,
        history_sessions: history_search::DEFAULT_SESSIONS,
    };

    /// The plan of the smoke test: a few runs with tiny sizes.
    const SMOKE: Self = Self {
        cold_warmup: 0,
        cold_runs: 1,
        first_runs: 1,
        rss_wait: Duration::from_millis(200),
        latency: latency::Sizes::SMOKE,
        transcript_bytes: 64 * 1024,
        transcript_warmup: 0,
        transcript_runs: 1,
        history_sessions: history_search::SMOKE_SESSIONS,
    };
}

/// Options of the `orch` subcommand (`dirigent-bench orch ...`).
#[derive(Debug, Parser)]
#[command(name = "dirigent-bench orch", about = "Orchestration benchmarks: dispatch and progress_path")]
struct OrchArgs {
    /// Starts of `dispatch` and status changes of `progress_path`. Default: 200 and 500.
    #[arg(long)]
    iterations: Option<usize>,
    /// Compare with the baseline; exit 1 above +10 % or above the absolute targets (150 ms, 16 ms).
    #[arg(long)]
    check: bool,
    /// Record this run as the baseline file.
    #[arg(long)]
    write_baseline: bool,
    /// The baseline file.
    #[arg(long, default_value = "crates/dirigent-bench/baselines/orch-baseline.json")]
    baseline: PathBuf,
    /// Milliseconds the fake agent sleeps in `spawn` (used to prove the absolute target fails).
    #[arg(long, default_value_t = 0)]
    spawn_delay_ms: u64,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str) == Some("orch") {
        return run_orch(&raw[1..]).await;
    }
    let args = Args::parse();
    if let Some(name) = args.case.as_deref() {
        return run_case(name).await;
    }
    let base = if args.smoke { Plan::SMOKE } else { Plan::FULL };
    let plan = Plan { history_sessions: args.history_sessions.unwrap_or(base.history_sessions), ..base };
    let report = run_all(&args, plan).await?;
    let stamped = Report { unix_time: report::unix_now(), ..report };

    let baseline_path = args.bench_dir.join("baseline.json");
    let results_path = args.bench_dir.join("results").join(format!("{}.json", stamped.unix_time));
    report::write_report(&results_path, &stamped)?;

    if args.write_baseline {
        report::write_report(&baseline_path, &stamped)?;
        print!("{}", report::render(&stamped, &report::evaluate(&stamped, None)));
        println!("Wrote baseline {}", baseline_path.display());
        return Ok(());
    }

    let baseline = if baseline_path.exists() { Some(report::read_report(&baseline_path)?) } else { None };
    let verdict = report::evaluate(&stamped, baseline.as_ref());
    print!("{}", report::render(&stamped, &verdict));
    println!("Result file {}", results_path.display());
    if verdict.exit_ok(args.strict_budgets) {
        Ok(())
    } else {
        std::process::exit(1);
    }
}

/// Runs the orchestration benchmarks, prints the rows and, with `--check`, the verdict. Exits 2 on a usage error and
/// 1 when the check fails.
async fn run_orch(args: &[String]) -> anyhow::Result<()> {
    let parsed = OrchArgs::parse_from(std::iter::once("orch".to_owned()).chain(args.iter().cloned()));
    if parsed.iterations == Some(0) {
        eprintln!("error: --iterations must be at least 1");
        std::process::exit(2);
    }
    let rows = orch_bench::run_all(parsed.iterations, Duration::from_millis(parsed.spawn_delay_ms)).await?;
    print!("{}", report::render_orch(&rows));
    if parsed.write_baseline {
        orch_bench::write_baseline(&parsed.baseline, &rows)?;
        println!("Wrote baseline {}", parsed.baseline.display());
        return Ok(());
    }
    if !parsed.check {
        return Ok(());
    }
    let baseline = orch_bench::read_baseline(&parsed.baseline)?;
    let result = orch_bench::check(&rows, &baseline);
    for note in &result.notes {
        println!("NOTE {note}");
    }
    for failure in &result.failures {
        println!("FAIL {failure}");
    }
    if result.passed() {
        println!("Result: PASS");
        Ok(())
    } else {
        println!("Result: FAIL");
        std::process::exit(1);
    }
}

/// Runs one named case and prints its report. Exits 1 when the case fails its budget.
async fn run_case(name: &str) -> anyhow::Result<()> {
    use dirigent_bench::cases::{browser_budget, docs_preview, sched};
    match name {
        "browser_budget" | "browser-budget" => {
            let verdict = browser_budget::check(Path::new(browser_budget::UI_DIST));
            print!("{}", browser_budget::render(&verdict));
            std::process::exit(verdict.exit_code());
        }
        "git_server" => {
            // The three git metrics of the full suite on their own (diff_10k_server_ms, git_status_5k_ms,
            // git_idle_rss_mb): a minute instead of the ten of the whole run, for tuning and for CI.
            let metrics = dirigent_bench::git_server::run(false).await?;
            for (name, value) in &metrics {
                println!("  {name:<28} {value:>10.3}");
            }
            let diff = metrics.get("diff_10k_server_ms").copied().unwrap_or(f64::INFINITY);
            println!("diff_10k_server_ms budget < 150: {}", if diff < 150.0 { "PASS" } else { "FAIL" });
            if diff < 150.0 { Ok(()) } else { std::process::exit(1) }
        }
        "docs_preview" => {
            let outcome = docs_preview::run()?;
            print!("{}", docs_preview::render(&outcome));
            if outcome.pass() {
                Ok(())
            } else {
                std::process::exit(1);
            }
        }
        "sched_tick_1000_automations" => {
            let outcome = sched::run_tick().await?;
            print!("{}", sched::render_tick(&outcome));
            if outcome.pass() { Ok(()) } else { std::process::exit(1) }
        }
        "cron_next_after" => {
            let outcome = sched::run_cron()?;
            print!("{}", sched::render_cron(&outcome));
            Ok(())
        }
        "sched_idle_rss" => {
            let outcome = sched::run_idle_rss().await?;
            print!("{}", sched::render_idle(&outcome));
            if outcome.pass() { Ok(()) } else { std::process::exit(1) }
        }
        "desktop_frame_encode" => {
            let outcome = dirigent_bench::desktop_bench::run()?;
            print!("{}", dirigent_bench::desktop_bench::render(&outcome));
            Ok(())
        }
        other => anyhow::bail!(
            "unknown case `{other}` (known: docs_preview, git_server, browser_budget, sched_tick_1000_automations, cron_next_after, sched_idle_rss, desktop_frame_encode)"
        ),
    }
}

/// Runs every measurement and returns the metrics. Regressions are decided in `main`, not here.
async fn run_all(args: &Args, plan: Plan) -> anyhow::Result<Report> {
    let mut metrics = std::collections::BTreeMap::new();
    let bin = match &args.server_bin {
        Some(path) => path.clone(),
        None => default_server_bin(),
    };
    let launch = ServerLaunch { bin, args: Vec::new(), history: !args.no_history };

    let cold = cold_start::measure(&launch, plan.cold_warmup, plan.cold_runs, plan.first_runs, plan.rss_wait)
        .await?;
    let mut restart_ms = cold.restart_ms.clone();
    metrics
        .insert("server_cold_start_ms_median".to_owned(), stats::median(&mut restart_ms).unwrap_or(f64::NAN));
    let mut restart_p95 = cold.restart_ms.clone();
    metrics.insert(
        "server_cold_start_ms_p95".to_owned(),
        stats::percentile(&mut restart_p95, 95.0).unwrap_or(f64::NAN),
    );
    let mut first_ms = cold.first_start_ms.clone();
    metrics
        .insert("server_first_start_ms_median".to_owned(), stats::median(&mut first_ms).unwrap_or(f64::NAN));
    let mut rss = cold.rss_mb.clone();
    metrics.insert("server_idle_rss_mb".to_owned(), stats::median(&mut rss).unwrap_or(f64::NAN));

    let wasm_file = wasm::find_wasm(&args.ui_dist)?;
    let size = wasm::measure_file(&wasm_file)?;
    #[allow(clippy::cast_precision_loss, reason = "byte counts are far below 2^53")]
    {
        metrics.insert("wasm_raw_bytes".to_owned(), size.raw_bytes as f64);
        metrics.insert("wasm_gzip_bytes".to_owned(), size.gzip_bytes as f64);
    }

    let scratch = tempfile::tempdir().context("cannot create a scratch directory")?;
    let epoch = Instant::now();
    let running = harness_start(scratch.path(), epoch).await?;
    let measured = latency::measure(&running, epoch, plan.latency).await?;
    let mut lat = measured.added_us;
    drop(running);
    metrics.insert("event_burst_per_s".to_owned(), measured.burst_per_s);
    metrics.insert(
        "event_added_latency_us_p50".to_owned(),
        stats::percentile(&mut lat, 50.0).unwrap_or(f64::NAN),
    );
    metrics.insert(
        "event_added_latency_us_p95".to_owned(),
        stats::percentile(&mut lat, 95.0).unwrap_or(f64::NAN),
    );
    metrics.insert(
        "event_added_latency_us_p99".to_owned(),
        stats::percentile(&mut lat, 99.0).unwrap_or(f64::NAN),
    );

    let transcript_dir = tempfile::tempdir().context("cannot create a transcript directory")?;
    let mut tr = transcript::measure(
        transcript_dir.path(),
        plan.transcript_bytes,
        plan.transcript_warmup,
        plan.transcript_runs,
    )
    .await?;
    metrics.insert("transcript_load_ms".to_owned(), stats::median(&mut tr).unwrap_or(f64::NAN));

    // Git benchmarks (GIT33) run BEFORE the 100,000-session history corpus: `history_search` leaves several
    // hundred MiB of freed Tantivy arenas in this process's glibc heap, which would both inflate `git_idle_rss_mb`
    // and force every `git` fork in `git_server` to copy those page tables.
    let smoke = args.smoke;
    let diff = tokio::task::spawn_blocking(move || diff_render::run(smoke))
        .await
        .context("diff render task failed")??;
    metrics.extend(diff);
    metrics.extend(git_server::run(smoke).await?);
    let merge = tokio::task::spawn_blocking(move || merge_bench::run(smoke))
        .await
        .context("merge bench task failed")??;
    metrics.extend(merge);

    // Blocking work (generation, indexing, searching) stays off the async runtime.
    let sessions = plan.history_sessions;
    let history = tokio::task::spawn_blocking(move || history_search::run(sessions))
        .await
        .context("history search task failed")??;
    metrics.extend(history);

    Ok(Report { unix_time: 0, metrics })
}

/// Starts the in-process app with the latency driver.
async fn harness_start(data_dir: &Path, epoch: Instant) -> anyhow::Result<dirigent_bench::harness::Running> {
    dirigent_bench::harness::start(data_dir, vec![LatencyDriver::new(epoch).arc()]).await
}

/// `dirigent` in the cargo target directory, from `CARGO_TARGET_DIR` or `target`.
fn default_server_bin() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    target.join("release").join("dirigent")
}
