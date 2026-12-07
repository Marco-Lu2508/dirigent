//! PI25 acceptance tests: the pure usage logic, run natively. The modules are included by path, as the other UI tests
//! include theirs. Components are only compiled for wasm32, not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/usage/breakdown.rs"]
mod breakdown;
#[path = "../src/usage/heatmap.rs"]
mod heatmap;
#[path = "../src/usage/state.rs"]
mod state;
#[path = "../src/usage/table.rs"]
mod table;
#[path = "../src/usage/trend.rs"]
mod trend;

use dirigent_types::{HeatmapCell, UsageBucket};

fn bucket(key: &str, cost: Option<i64>) -> UsageBucket {
    UsageBucket {
        key: key.to_owned(),
        label: format!("synthetic {key}"),
        input: 10,
        output: 5,
        cache_read: 0,
        cache_write: 0,
        cost_micros: cost,
        sessions: 1,
    }
}

/// Test 1: a 366-day range renders 366 heatmap cells, counted in the view model.
#[test]
fn heatmap_366_days_gives_366_cells() {
    let from = "2025-12-07";
    let to = "2026-12-07";
    let cells = heatmap::cells(from, to, &[]).expect("valid range");
    assert_eq!(cells.len(), 366);
    assert_eq!(cells.first().map(|c| c.day.as_str()), Some(from));
    assert_eq!(cells.last().map(|c| c.day.as_str()), Some(to));
}

/// Test 2: an unpriced model shows the not-priced text and no currency value.
#[test]
fn unpriced_model_shows_not_priced_and_no_currency() {
    let text = breakdown::cost_text(None);
    assert_eq!(text, breakdown::UNKNOWN);
    assert!(!text.contains('$'));
    let rows = breakdown::rows(&[bucket("model-x", None)]);
    assert_eq!(rows[0].cost, None);
    assert_eq!(breakdown::NOT_PRICED, "not priced");
}

/// Test 3: a session table with 2,000 rows renders no more than the viewport plus overscan.
#[test]
fn session_table_2000_rows_renders_viewport_plus_overscan() {
    let w = table::window(2_000, 15_000, 600, 30);
    assert!(w.len() <= 20 + 2 * table::OVERSCAN);
    assert!(!w.is_empty());
}

#[test]
fn colour_levels_follow_quarters_of_the_busiest_day() {
    assert_eq!(heatmap::level_for(0, 100), 0);
    assert_eq!(heatmap::level_for(1, 100), 1);
    assert_eq!(heatmap::level_for(25, 100), 2);
    assert_eq!(heatmap::level_for(75, 100), 4);
    assert_eq!(heatmap::level_for(100, 100), 4);
}

#[test]
fn heatmap_cell_has_a_text_alternative() {
    let cells =
        heatmap::cells("2026-03-01", "2026-03-01", &[HeatmapCell { day: "2026-03-01".into(), tokens: 42 }])
            .expect("one day");
    let text = heatmap::alt_text(&cells[0]);
    assert!(text.contains("2026-03-01"));
    assert!(text.contains("42 tokens"));
}

#[test]
fn leap_day_and_invalid_days() {
    assert!(heatmap::parse_day("2028-02-29").is_some());
    assert!(heatmap::parse_day("2026-02-29").is_none());
    assert!(heatmap::parse_day("2026-13-01").is_none());
    assert!(heatmap::parse_day("2026-1-01").is_none());
    let d = heatmap::parse_day("2026-12-07").expect("valid");
    assert_eq!(heatmap::format_day(d), "2026-12-07");
}

#[test]
fn reversed_and_too_long_ranges_are_refused() {
    assert_eq!(heatmap::cells("2026-02-02", "2026-02-01", &[]).err(), Some(heatmap::HeatmapError::Reversed));
    assert_eq!(heatmap::cells("0001-01-01", "9999-12-31", &[]).err(), Some(heatmap::HeatmapError::TooLong));
}

#[test]
fn server_cells_of_one_day_are_summed_and_overflow_is_refused() {
    let usage = [
        HeatmapCell { day: "2026-01-01".into(), tokens: 2 },
        HeatmapCell { day: "2026-01-01".into(), tokens: 3 },
    ];
    let cells = heatmap::cells("2026-01-01", "2026-01-01", &usage).expect("sum");
    assert_eq!(cells[0].tokens, 5);
    let big = [
        HeatmapCell { day: "2026-01-01".into(), tokens: u64::MAX },
        HeatmapCell { day: "2026-01-01".into(), tokens: 1 },
    ];
    assert_eq!(heatmap::cells("2026-01-01", "2026-01-01", &big).err(), Some(heatmap::HeatmapError::Overflow));
}

#[test]
fn money_boundaries_and_refusal() {
    assert_eq!(breakdown::format_micros(0).as_deref(), Some("$0.000000"));
    assert_eq!(breakdown::format_micros(999_999).as_deref(), Some("$0.999999"));
    assert_eq!(breakdown::format_micros(1_000_000).as_deref(), Some("$1.000000"));
    assert_eq!(breakdown::format_micros(-5), None);
}

#[test]
fn mixed_total_marks_unknown_costs() {
    assert_eq!(breakdown::total_text(&[Some(2_000_000), None]), "$2.000000 (some costs unknown)");
}

#[test]
fn cache_hit_rate_is_integer_percent() {
    assert_eq!(trend::cache_hit_percent(1, 2), Some(33));
    assert_eq!(trend::cache_hit_percent(0, 0), None);
    assert_eq!(trend::cache_hit_percent(u64::MAX, 1), None);
}

#[test]
fn breakdown_sorts_unknown_costs_last() {
    let mut rows = vec![
        breakdown::Row { label: "a".into(), tokens: 1, cost: None, sessions: 1 },
        breakdown::Row { label: "b".into(), tokens: 1, cost: Some(5), sessions: 1 },
    ];
    breakdown::sort_rows(&mut rows, breakdown::SortBy::Cost, true);
    assert!(rows.last().is_some_and(|r| r.cost.is_none()));
}

#[test]
fn usage_revision_marks_views_stale() {
    use dirigent_types::UsageEvent;
    let mut s = state::UsageState::default();
    state::apply(&mut s, &UsageEvent::Changed { revision: 4 });
    assert!(s.is_stale());
}
