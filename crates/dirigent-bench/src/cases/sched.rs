//! The scheduling cases of P3 (CS14, `docs/plans/P3-sched.md` section 7): `sched_tick_1000_automations`,
//! `cron_next_after` and `sched_idle_rss`.
//!
//! Every fixture is generated in code or read from the fixed cron fixture of `dirigent-sched`, so every run measures the
//! same inputs. The tick case uses a fixed instant and no fire is due at it, so the measured cost is the sweep, the claim
//! query and the tick bookkeeping, not agent work. Timings are medians or 95th percentiles of repeated runs and are only
//! meaningful on an idle machine.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use chrono::{DateTime, Utc};
use dirigent_sched::runner::Scheduler as RunnerScheduler;
use dirigent_sched::scheduler::{Scheduler as Facade, SystemWallClock};
use dirigent_sched::store::AutomationStore;
use dirigent_sched::{cron, zone::resolve_zone};
use dirigent_types::{AgentBinding, AutomationDraft};
use tempfile::TempDir;

use crate::cases::docs_preview::resident_mb;
use crate::stats;

/// Automations in the tick fixture.
pub const TICK_AUTOMATIONS: usize = 1_000;
/// Tick calls timed for the 95th percentile.
pub const TICK_SAMPLES: usize = 100;
/// Budget of the 95th percentile of one tick, in milliseconds (P3-sched section 7: "under 5 ms").
pub const TICK_LIMIT_MS: f64 = 5.0;
/// Expressions timed by `cron_next_after` (P3-sched section 7: "10,000 expressions").
pub const CRON_EXPRESSIONS: usize = 10_000;
/// Passes over the cron fixture; the median pass is reported.
pub const CRON_RUNS: usize = 5;
/// Idle resident memory limit in MB (mebibytes), the `server_idle_rss_mb` budget of ARCHITECTURE.md section 7.
pub const IDLE_RSS_LIMIT_MB: f64 = 60.0;
/// The fixed instant every fixture and tick uses (2026-12-07 00:00 UTC).
pub const NOW: &str = "2026-12-07T00:00:00Z";
/// Zones the cron fixture is spread over; expression `i` uses `ZONES[i % 5]`.
pub const ZONES: [&str; 5] = ["UTC", "Europe/Berlin", "America/New_York", "Asia/Tokyo", "Australia/Sydney"];
/// The cron fixture of the scheduler crate: `expression | zone | after | expected`.
const CRON_FIXTURE: &str = include_str!("../../../dirigent-sched/tests/fixtures/cron_cases.txt");

/// Outcome of the tick case.
#[derive(Debug, Clone, PartialEq)]
pub struct TickOutcome {
    /// 95th percentile of one tick, in milliseconds.
    pub p95_ms: f64,
    /// Median of one tick, in milliseconds.
    pub median_ms: f64,
    /// Ticks timed.
    pub samples: usize,
}

impl TickOutcome {
    /// True when the 95th percentile is strictly below [`TICK_LIMIT_MS`].
    #[must_use]
    pub fn pass(&self) -> bool {
        self.p95_ms < TICK_LIMIT_MS
    }
}

/// Outcome of the cron case.
#[derive(Debug, Clone, PartialEq)]
pub struct CronOutcome {
    /// Median total time of one pass over all expressions, in milliseconds.
    pub total_ms: f64,
    /// Expressions in one pass.
    pub expressions: usize,
    /// Expressions that produced a next instant in the last pass.
    pub found: usize,
}

/// Outcome of the idle RSS case.
#[derive(Debug, Clone, PartialEq)]
pub struct IdleOutcome {
    /// Resident memory with the scheduler running and no automations, in MB; `None` where `/proc` is absent.
    pub rss_mb: Option<f64>,
}

impl IdleOutcome {
    /// True when the memory is measured and strictly below [`IDLE_RSS_LIMIT_MB`].
    #[must_use]
    pub fn pass(&self) -> bool {
        self.rss_mb.is_some_and(|mb| mb < IDLE_RSS_LIMIT_MB)
    }
}

/// The fixed instant of every fixture.
///
/// # Panics
///
/// Never: [`NOW`] is a valid RFC 3339 instant.
#[must_use]
pub fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(NOW).map_or_else(|_| DateTime::<Utc>::UNIX_EPOCH, |t| t.with_timezone(&Utc))
}

/// The draft of automation `index`. Each one fires at a different minute within the first 17 hours, so none is due at [`now`].
#[must_use]
pub fn automation_draft(index: usize) -> AutomationDraft {
    AutomationDraft {
        id: None,
        name: format!("auto-{index:04}"),
        prompt: "Summarise the open tasks.".to_owned(),
        agent: AgentBinding { agent_session_id: "sess-bench".to_owned(), ..AgentBinding::default() },
        cwd: "/srv/project".to_owned(),
        zone: "UTC".to_owned(),
        cron: Some(format!("{} {} * * *", index % 60, (index / 60) % 24)),
        enabled: true,
    }
}

/// Creates a temporary database holding `count` enabled automations.
///
/// # Errors
///
/// Fails when the database cannot be opened or a draft is refused.
pub async fn build_store(count: usize) -> anyhow::Result<(TempDir, AutomationStore)> {
    let dir = TempDir::new().context("cannot create temp dir")?;
    let store = AutomationStore::open(&dir.path().join("sched.db")).context("cannot open store")?;
    for index in 0..count {
        store
            .create(automation_draft(index), now())
            .await
            .with_context(|| format!("cannot create automation {index}"))?;
    }
    Ok((dir, store))
}

/// Runs the tick case: [`TICK_SAMPLES`] ticks at [`now`] over [`TICK_AUTOMATIONS`] automations.
///
/// # Errors
///
/// Fails when the fixture cannot be built, a tick reports an error, or a tick fires a run (which would mean the
/// fixture is wrong).
pub async fn run_tick() -> anyhow::Result<TickOutcome> {
    let (_dir, store) = build_store(TICK_AUTOMATIONS).await?;
    let scheduler = RunnerScheduler::new(store, Vec::new(), "bench", Duration::from_secs(60));
    let at = now();
    let mut times = Vec::with_capacity(TICK_SAMPLES);
    for _ in 0..TICK_SAMPLES {
        let started = Instant::now();
        let report = scheduler.tick(at).await;
        times.push(started.elapsed().as_secs_f64() * 1_000.0);
        anyhow::ensure!(report.errors.is_empty(), "tick reported errors: {:?}", report.errors);
        anyhow::ensure!(
            report.runs.is_empty(),
            "tick fired {} runs; the fixture must have none due",
            report.runs.len()
        );
    }
    let p95_ms = stats::percentile(&mut times, 95.0).context("no tick was timed")?;
    let median_ms = stats::median(&mut times).context("no tick was timed")?;
    Ok(TickOutcome { p95_ms, median_ms, samples: TICK_SAMPLES })
}

/// One parsed fixture row: the expression and the instant it is computed from.
struct Row {
    schedule: cron::CronSchedule,
    after: DateTime<Utc>,
}

/// The valid data rows of the cron fixture (comments and blank lines dropped), as written in the fixture file.
#[must_use]
pub fn cron_fixture_lines() -> Vec<&'static str> {
    CRON_FIXTURE.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect()
}

/// The valid rows of the cron fixture. Comment lines and rows whose expression is refused are skipped.
///
/// # Errors
///
/// Fails when a row's instant is not RFC 3339, or when no valid row is left.
fn fixture_rows() -> anyhow::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for line in cron_fixture_lines() {
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        let [expr, _zone, after, _expected] = fields.as_slice() else {
            continue;
        };
        let Ok(schedule) = cron::parse(expr) else {
            continue;
        };
        let after = DateTime::parse_from_rfc3339(after)
            .with_context(|| format!("bad instant in fixture: {after}"))?;
        rows.push(Row { schedule, after: after.with_timezone(&Utc) });
    }
    anyhow::ensure!(!rows.is_empty(), "the cron fixture has no valid rows");
    Ok(rows)
}

/// One pass: `count` next-instant computations, cycling the fixture rows and the zones.
fn run_pass(rows: &[Row], zones: &[chrono_tz::Tz], count: usize) -> usize {
    rows.iter()
        .cycle()
        .zip(zones.iter().cycle())
        .take(count)
        .filter(|(row, zone)| cron::next_after(&row.schedule, row.after, **zone).is_some())
        .count()
}

/// Runs the cron case: [`CRON_RUNS`] passes over [`CRON_EXPRESSIONS`] computations, the median pass is reported.
///
/// # Errors
///
/// Fails when the fixture or a zone cannot be read.
pub fn run_cron() -> anyhow::Result<CronOutcome> {
    let rows = fixture_rows()?;
    let zones: Vec<_> = ZONES.iter().map(|name| resolve_zone(name)).collect::<Result<_, _>>()?;
    let mut times = Vec::with_capacity(CRON_RUNS);
    let mut found = 0;
    for _ in 0..CRON_RUNS {
        let started = Instant::now();
        found = run_pass(&rows, &zones, CRON_EXPRESSIONS);
        times.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    let total_ms = stats::median(&mut times).context("no pass was timed")?;
    Ok(CronOutcome { total_ms, expressions: CRON_EXPRESSIONS, found })
}

/// Runs the idle RSS case: starts the scheduler facade with zero automations, lets it settle and reads the resident set.
///
/// # Errors
///
/// Fails when the store cannot be opened or the facade cannot start.
pub async fn run_idle_rss() -> anyhow::Result<IdleOutcome> {
    let dir = TempDir::new().context("cannot create temp dir")?;
    let facade = Facade::new(
        &dir.path().join("sched.db"),
        Arc::new(SystemWallClock),
        Vec::new(),
        "bench",
        Duration::from_secs(60),
    )
    .context("cannot open the scheduler")?;
    facade.start();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let rss_mb = resident_mb();
    facade.stop().await;
    Ok(IdleOutcome { rss_mb })
}

/// The human-readable report of the tick case, one line.
#[must_use]
pub fn render_tick(outcome: &TickOutcome) -> String {
    let verdict = if outcome.pass() { "PASS" } else { "FAIL" };
    format!(
        "sched_tick_1000_automations: {TICK_AUTOMATIONS} automations, {} ticks, p95 {:.3} ms, median {:.3} ms \
         (budget < {TICK_LIMIT_MS} ms): {verdict}\n",
        outcome.samples, outcome.p95_ms, outcome.median_ms,
    )
}

/// The human-readable report of the cron case, one line.
#[must_use]
pub fn render_cron(outcome: &CronOutcome) -> String {
    format!(
        "cron_next_after: {} expressions, median pass {:.3} ms, {} with a next instant (regression gate 10 % per run)\n",
        outcome.expressions, outcome.total_ms, outcome.found,
    )
}

/// The human-readable report of the idle RSS case, one line.
#[must_use]
pub fn render_idle(outcome: &IdleOutcome) -> String {
    let rss = outcome.rss_mb.map_or_else(|| "unavailable".to_owned(), |mb| format!("{mb:.1} MB"));
    let verdict = if outcome.pass() { "PASS" } else { "FAIL" };
    format!("sched_idle_rss: zero automations, RSS {rss} (budget < {IDLE_RSS_LIMIT_MB} MB): {verdict}\n")
}
