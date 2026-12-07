//! Results of one run: the JSON written to `bench/results/`, the comparison with the baseline and the exit verdict.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::budget::{BudgetResult, Regression, check_budgets, find_regressions};

/// Measured values of one run, keyed by metric name, plus the time the run started (Unix seconds).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Unix time in seconds when the run started.
    pub unix_time: u64,
    /// Every measured metric.
    pub metrics: BTreeMap<String, f64>,
}

/// The comparison of a report with its baseline and with the budgets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Verdict {
    /// One entry per budget.
    pub budgets: Vec<BudgetResult>,
    /// Metrics more than 10 % above the baseline. Empty when there is no baseline.
    pub regressions: Vec<Regression>,
    /// Whether a baseline was available to compare with.
    pub baseline_found: bool,
}

impl Verdict {
    /// True when every budget passes and no metric regressed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.budgets.iter().all(|b| b.pass) && self.regressions.is_empty()
    }

    /// The process exit decision. Regressions against an existing baseline always fail the run. Budget failures fail
    /// it only with `strict_budgets`; they are reported either way.
    #[must_use]
    pub fn exit_ok(&self, strict_budgets: bool) -> bool {
        self.regressions.is_empty() && (!strict_budgets || self.budgets.iter().all(|b| b.pass))
    }
}

/// Compares `report` with the budgets and, when present, with `baseline`.
#[must_use]
pub fn evaluate(report: &Report, baseline: Option<&Report>) -> Verdict {
    Verdict {
        budgets: check_budgets(&report.metrics),
        regressions: baseline.map_or_else(Vec::new, |b| find_regressions(&report.metrics, &b.metrics)),
        baseline_found: baseline.is_some(),
    }
}

/// Current Unix time in whole seconds. A clock before 1970 yields 0.
#[must_use]
pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Writes `report` as pretty JSON to `path`, creating parent directories.
///
/// # Errors
///
/// Fails if the directory cannot be created, the report cannot be serialised, or the file cannot be written.
pub fn write_report(path: &Path, report: &Report) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(report).context("cannot serialise the report")?;
    std::fs::write(path, json + "\n").with_context(|| format!("cannot write {}", path.display()))
}

/// Reads a report written by [`write_report`].
///
/// # Errors
///
/// Fails if the file cannot be read or is not a valid report.
pub fn read_report(path: &Path) -> anyhow::Result<Report> {
    let text = std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("{} is not a valid report", path.display()))
}

/// Human-readable summary: one line per metric, then the budget and regression verdicts.
#[must_use]
pub fn render(report: &Report, verdict: &Verdict) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Measured metrics:");
    for (name, value) in &report.metrics {
        let _ = writeln!(out, "  {name:<32} {value:>14.3}");
    }
    let _ = writeln!(out, "Budgets:");
    for b in &verdict.budgets {
        let shown = b.value.map_or_else(|| "not measured".to_owned(), |v| format!("{v:.3}"));
        let state = if b.pass { "PASS" } else { "FAIL" };
        let _ = writeln!(out, "  {state} {:<32} {shown} (limit < {:.3})", b.metric, b.limit);
    }
    if !verdict.baseline_found {
        let _ = writeln!(out, "No baseline to compare with; regression check skipped.");
    } else if verdict.regressions.is_empty() {
        let _ = writeln!(out, "Regressions vs baseline: none.");
    } else {
        let _ = writeln!(out, "Regressions vs baseline (more than 10 % worse):");
        for r in &verdict.regressions {
            let _ = writeln!(
                out,
                "  REGRESSION {:<32} {:.3} -> {:.3} ({:+.1} %)",
                r.metric, r.baseline, r.current, r.change_pct
            );
        }
    }
    let _ = writeln!(out, "Result: {}", if verdict.passed() { "PASS" } else { "FAIL" });
    out
}

/// One orchestration benchmark row: the name and its latency percentiles in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct OrchRow {
    /// `dispatch` or `progress_path`.
    pub name: &'static str,
    /// Median of the samples, milliseconds.
    pub p50_ms: f64,
    /// Nearest-rank 95th percentile of the samples, milliseconds.
    pub p95_ms: f64,
    /// Number of samples behind the percentiles.
    pub samples: usize,
}

/// The metrics of the orchestration rows, keyed by the two named rows of CO12.
#[must_use]
pub fn orch_metrics(rows: &[OrchRow]) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for row in rows {
        let key = match row.name {
            "dispatch" => "orch_dispatch",
            "progress_path" => "orch_progress_path",
            _ => continue,
        };
        out.insert(format!("{key}_p50_ms"), row.p50_ms);
        out.insert(format!("{key}_p95_ms"), row.p95_ms);
    }
    out
}

/// Human-readable table of the orchestration rows.
#[must_use]
pub fn render_orch(rows: &[OrchRow]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Orchestration benchmarks:");
    for row in rows {
        let _ = writeln!(
            out,
            "  {:<16} p50 {:>10.3} ms  p95 {:>10.3} ms  ({} samples)",
            row.name, row.p50_ms, row.p95_ms, row.samples
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(pairs: &[(&str, f64)]) -> Report {
        Report { unix_time: 0, metrics: pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect() }
    }

    #[test]
    fn verdict_fails_on_regression_even_when_budgets_pass() {
        let current = report(&[("server_idle_rss_mb", 20.0)]);
        let baseline = report(&[("server_idle_rss_mb", 10.0)]);
        let verdict = evaluate(&current, Some(&baseline));
        assert!(verdict.budgets.iter().all(|b| b.metric != "server_idle_rss_mb" || b.pass));
        assert_eq!(verdict.regressions.len(), 1);
        assert!(!verdict.passed());
    }

    #[test]
    fn budget_failure_exits_ok_unless_strict() {
        let current = report(&[("transcript_load_ms", 500.0)]);
        let verdict = evaluate(&current, None);
        assert!(verdict.exit_ok(false), "budget failure alone must not fail the default run");
        assert!(!verdict.exit_ok(true), "strict budgets must fail on a budget failure");
    }

    #[test]
    fn regression_fails_the_run_even_without_strict() {
        let current = report(&[("server_idle_rss_mb", 20.0)]);
        let baseline = report(&[("server_idle_rss_mb", 10.0)]);
        assert!(!evaluate(&current, Some(&baseline)).exit_ok(false));
    }

    #[test]
    fn missing_baseline_skips_regression_check() {
        let verdict = evaluate(&report(&[("server_idle_rss_mb", 10.0)]), None);
        assert!(!verdict.baseline_found);
        assert_eq!(verdict.regressions.len(), 0);
    }

    #[test]
    fn report_round_trips_through_json_file() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("nested/baseline.json");
        let original = report(&[("wasm_gzip_bytes", 1234.0)]);
        write_report(&path, &original)?;
        assert_eq!(read_report(&path)?, original);
        Ok(())
    }

    #[test]
    fn render_names_failing_budget() {
        let current = report(&[("transcript_load_ms", 500.0)]);
        let verdict = evaluate(&current, None);
        let text = render(&current, &verdict);
        assert!(text.contains("FAIL transcript_load_ms"));
        assert!(text.ends_with("Result: FAIL\n"));
    }
}
