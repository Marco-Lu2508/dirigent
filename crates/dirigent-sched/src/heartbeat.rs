//! The merged schedule list: Dirigent automations, Hermes cron jobs and Prime heartbeats in one order.
//!
//! This module only merges rows that the caller already holds. Hermes rows come from `AgentRequest::Schedules` and
//! Prime rows from `HeartbeatsList`; neither is copied into the store (D1). The driver calls are wired in CS7.

use std::cmp::Ordering;

use chrono::{DateTime, Utc};
use dirigent_types::{Automation, ScheduleRow, ScheduleSource};

/// Label shown for an automation without a cron expression.
const ON_DEMAND: &str = "on demand";

/// Merges the three sources into one list.
///
/// Rows are sorted by `next_run_utc` ascending, rows without a next run last, then by `label`. Times that do not
/// parse as RFC 3339 count as no next run. Equal keys keep their input order (automations, then Hermes, then Prime).
pub fn merged_rows(
    automations: &[Automation],
    hermes: &[ScheduleRow],
    prime: &[ScheduleRow],
) -> Vec<ScheduleRow> {
    let rows =
        automations.iter().map(automation_row).chain(hermes.iter().cloned()).chain(prime.iter().cloned());
    let mut keyed: Vec<(Option<DateTime<Utc>>, ScheduleRow)> =
        rows.map(|row| (parse_utc(row.next_run_utc.as_deref()), row)).collect();
    keyed.sort_by(|(a_next, a), (b_next, b)| cmp_next(*a_next, *b_next).then_with(|| a.label.cmp(&b.label)));
    keyed.into_iter().map(|(_, row)| row).collect()
}

/// The schedule row of one automation.
fn automation_row(automation: &Automation) -> ScheduleRow {
    ScheduleRow {
        source: ScheduleSource::Automation,
        id: automation.id.clone(),
        label: automation.name.clone(),
        schedule: automation.cron.clone().unwrap_or_else(|| ON_DEMAND.to_owned()),
        next_run_utc: automation.next_run_utc.clone(),
        paused: !automation.enabled,
    }
}

/// Parses an RFC 3339 instant and converts it to UTC.
fn parse_utc(text: Option<&str>) -> Option<DateTime<Utc>> {
    text.and_then(|value| DateTime::parse_from_rfc3339(value).ok()).map(|at| at.with_timezone(&Utc))
}

/// Orders next runs ascending with `None` after every instant.
fn cmp_next(a: Option<DateTime<Utc>>, b: Option<DateTime<Utc>>) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
