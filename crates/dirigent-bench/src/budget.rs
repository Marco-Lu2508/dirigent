//! The P0 performance budgets (ARCHITECTURE.md section 7) and the rule for regressions against the baseline.
//!
//! Every metric is lower-is-better. A budget is a pass when the value is strictly below its limit. A regression is
//! a metric more than [`REGRESSION_TOLERANCE`] above its baseline value.

use std::collections::BTreeMap;

/// A metric more than this fraction above its baseline is a regression (10 %).
pub const REGRESSION_TOLERANCE: f64 = 0.10;

/// One budget: the metric must stay strictly below `limit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Budget {
    /// Metric key in the report.
    pub metric: &'static str,
    /// Exclusive upper limit, in the metric's unit.
    pub limit: f64,
    /// Human-readable description of what is measured.
    pub description: &'static str,
}

/// The P0 budgets, the history search budget and the git budgets (P2 GIT33). Megabytes are mebibytes (2^20 bytes).
pub const BUDGETS: [Budget; 8] = [
    Budget {
        metric: "server_cold_start_ms_median",
        limit: 50.0,
        description: "server cold start to /healthz 200 (median of runs)",
    },
    Budget {
        metric: "server_idle_rss_mb",
        limit: 60.0,
        description: "server idle RSS two seconds after start",
    },
    Budget {
        metric: "event_added_latency_us_p95",
        limit: 16_000.0,
        description: "added latency from agent chunk emit to WebSocket receipt (p95)",
    },
    Budget {
        metric: "wasm_gzip_bytes",
        limit: 2.0 * 1024.0 * 1024.0,
        description: "WebAssembly bundle, gzip level 9",
    },
    Budget {
        metric: "transcript_load_ms",
        limit: 300.0,
        description: "10 MiB transcript returned in full (median)",
    },
    Budget {
        metric: "history_search_p95_ms",
        limit: 50.0,
        description: "history full-text search at 100,000 sessions (p95 of 200 queries)",
    },
    Budget {
        metric: "diff_render_10k_ms",
        limit: 100.0,
        description: "10,000-line diff render pipeline, median",
    },
    Budget {
        metric: "diff_10k_server_ms",
        limit: 150.0,
        description: "server side of the same diff, median",
    },
];

/// Outcome of one budget check.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct BudgetResult {
    /// Metric key.
    pub metric: &'static str,
    /// The limit the value had to stay below.
    pub limit: f64,
    /// The measured value; `None` when the metric was not measured.
    pub value: Option<f64>,
    /// True when the value exists and is strictly below the limit.
    pub pass: bool,
}

/// Checks every [`BUDGETS`] entry against `metrics`. A missing metric is a fail.
#[must_use]
pub fn check_budgets(metrics: &BTreeMap<String, f64>) -> Vec<BudgetResult> {
    BUDGETS
        .iter()
        .map(|budget| {
            let value = metrics.get(budget.metric).copied();
            BudgetResult {
                metric: budget.metric,
                limit: budget.limit,
                value,
                pass: value.is_some_and(|v| v < budget.limit),
            }
        })
        .collect()
}

/// A metric that got more than [`REGRESSION_TOLERANCE`] worse than the baseline.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Regression {
    /// Metric key.
    pub metric: String,
    /// Baseline value.
    pub baseline: f64,
    /// Current value.
    pub current: f64,
    /// Relative change in percent; infinite when the baseline is zero.
    pub change_pct: f64,
}

/// True when `current` is more than [`REGRESSION_TOLERANCE`] above `baseline`.
///
/// A zero baseline is a regression for any positive current value, because no relative change can be computed.
#[must_use]
pub fn is_regression(baseline: f64, current: f64) -> bool {
    if baseline <= 0.0 {
        return current > 0.0;
    }
    current > baseline * (1.0 + REGRESSION_TOLERANCE)
}

/// Every metric present in both maps whose current value regressed. Metrics missing from the baseline are ignored.
#[must_use]
pub fn find_regressions(
    current: &BTreeMap<String, f64>,
    baseline: &BTreeMap<String, f64>,
) -> Vec<Regression> {
    current
        .iter()
        .filter_map(|(metric, &now)| {
            let &before = baseline.get(metric)?;
            if !is_regression(before, now) {
                return None;
            }
            let change_pct = if before > 0.0 { (now - before) / before * 100.0 } else { f64::INFINITY };
            Some(Regression { metric: metric.clone(), baseline: before, current: now, change_pct })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(pairs: &[(&str, f64)]) -> BTreeMap<String, f64> {
        pairs.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect()
    }

    #[test]
    fn exactly_ten_percent_worse_is_not_a_regression() {
        assert!(!is_regression(100.0, 110.0));
        assert!(is_regression(100.0, 110.01));
    }

    #[test]
    fn improvements_are_not_regressions() {
        assert!(!is_regression(100.0, 10.0));
        assert!(!is_regression(100.0, 100.0));
    }

    #[test]
    fn zero_baseline_regresses_on_any_positive_value() {
        assert!(!is_regression(0.0, 0.0));
        assert!(is_regression(0.0, 0.5));
    }

    #[test]
    fn regressions_only_cover_shared_metrics() {
        let baseline = metrics(&[("a", 10.0), ("b", 10.0)]);
        let current = metrics(&[("a", 12.0), ("b", 10.5), ("c", 999.0)]);
        let found = find_regressions(&current, &baseline);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].metric, "a");
        assert!((found[0].change_pct - 20.0).abs() < 1e-9);
    }

    #[test]
    fn history_search_budget_is_strict_at_fifty_ms() {
        let at_limit = metrics(&[("history_search_p95_ms", 50.0)]);
        let found = check_budgets(&at_limit);
        let history = found.iter().find(|r| r.metric == "history_search_p95_ms");
        assert!(history.is_some_and(|r| (r.limit - 50.0).abs() < 1e-9 && !r.pass));
        let under = metrics(&[("history_search_p95_ms", 49.9)]);
        let found = check_budgets(&under);
        assert!(found.iter().any(|r| r.metric == "history_search_p95_ms" && r.pass));
    }

    #[test]
    fn budget_is_strict_and_missing_metric_fails() {
        let all_pass = metrics(&[
            ("server_cold_start_ms_median", 49.9),
            ("server_idle_rss_mb", 59.0),
            ("event_added_latency_us_p95", 15_999.0),
            ("wasm_gzip_bytes", 2_000_000.0),
            ("transcript_load_ms", 299.0),
            ("history_search_p95_ms", 49.0),
            ("diff_render_10k_ms", 99.9),
            ("diff_10k_server_ms", 149.9),
        ]);
        assert!(check_budgets(&all_pass).iter().all(|r| r.pass));

        let at_limit = metrics(&[("server_cold_start_ms_median", 50.0)]);
        let results = check_budgets(&at_limit);
        let cold = results.iter().find(|r| r.metric == "server_cold_start_ms_median");
        assert!(cold.is_some_and(|r| !r.pass));
        let rss = results.iter().find(|r| r.metric == "server_idle_rss_mb");
        assert!(rss.is_some_and(|r| r.value.is_none() && !r.pass));
    }
}
