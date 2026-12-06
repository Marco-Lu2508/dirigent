//! Acceptance tests for CS1: cron parsing and next-run computation.
#![allow(clippy::expect_used, clippy::panic)]

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use dirigent_sched::SchedError;
use dirigent_sched::cron::{next_after, parse};

const CASES: &str = include_str!("fixtures/cron_cases.txt");

/// One fixture row: `expression | zone | after | expected`.
struct Case {
    line: usize,
    expr: &'static str,
    zone: &'static str,
    after: &'static str,
    expected: &'static str,
}

fn instant(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).expect("fixture instant is RFC 3339").with_timezone(&Utc)
}

fn zone(name: &str) -> Tz {
    name.parse().expect("fixture zone is an IANA name")
}

fn cases() -> Vec<Case> {
    CASES
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|(i, l)| {
            let parts: Vec<&str> = l.split(" | ").collect();
            assert_eq!(parts.len(), 4, "fixture line {} must have four columns", i + 1);
            Case {
                line: i + 1,
                expr: parts[0].trim(),
                zone: parts[1].trim(),
                after: parts[2].trim(),
                expected: parts[3].trim(),
            }
        })
        .collect()
}

#[test]
fn five_fields_are_accepted_and_others_refused() {
    assert!(parse("*/15 * * * *").is_ok());
    assert!(matches!(parse("0 0 * *"), Err(SchedError::InvalidCron(_))));
    assert!(matches!(parse("* * * * * *"), Err(SchedError::InvalidCron(_))));
}

#[test]
fn every_fixture_row_gives_the_expected_instant() {
    let rows = cases();
    assert!(rows.len() >= 40, "fixture needs at least 40 rows, has {}", rows.len());
    for row in rows {
        let parsed = parse(row.expr);
        if row.expected == "invalid" {
            assert!(
                matches!(parsed, Err(SchedError::InvalidCron(_))),
                "line {}: `{}` must be refused",
                row.line,
                row.expr
            );
            continue;
        }
        let schedule = parsed.unwrap_or_else(|e| panic!("line {}: `{}` refused: {e}", row.line, row.expr));
        let got = next_after(&schedule, instant(row.after), zone(row.zone));
        let want = if row.expected == "none" { None } else { Some(instant(row.expected)) };
        assert_eq!(got, want, "line {}: `{}` in {} after {}", row.line, row.expr, row.zone, row.after);
    }
}

#[test]
fn next_after_is_strictly_monotonic() {
    let schedule = parse("*/5 * * * *").expect("valid expression");
    let mut current = instant("2026-01-15T10:00:00Z");
    for step in 0..1000 {
        let next = next_after(&schedule, current, Tz::UTC).expect("*/5 always fires");
        assert!(next > current, "step {step}: {next} is not after {current}");
        current = next;
    }
}

#[test]
fn impossible_date_never_fires_in_2026() {
    let schedule = parse("0 0 31 2 *").expect("valid expression");
    assert_eq!(next_after(&schedule, instant("2026-01-01T00:00:00Z"), Tz::UTC), None);
}
