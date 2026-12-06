//! Acceptance tests for CS6: the merged schedule list over automations, Hermes rows and Prime rows.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use dirigent_sched::heartbeat::merged_rows;
use dirigent_types::session::AgentBinding;
use dirigent_types::{Automation, ScheduleRow, ScheduleSource};

fn automation(id: &str, name: &str, next: Option<&str>) -> Automation {
    Automation {
        id: id.to_owned(),
        name: name.to_owned(),
        prompt: "p".to_owned(),
        agent: AgentBinding::new("session-1"),
        cwd: "/tmp".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: Some("0 10 * * *".to_owned()),
        enabled: true,
        next_run_utc: next.map(str::to_owned),
        last_run_utc: None,
    }
}

fn row(source: ScheduleSource, id: &str, label: &str, next: Option<&str>) -> ScheduleRow {
    ScheduleRow {
        source,
        id: id.to_owned(),
        label: label.to_owned(),
        schedule: "0 9 * * *".to_owned(),
        next_run_utc: next.map(str::to_owned),
        paused: false,
    }
}

/// Test 2: an automation due at 10:00, a Hermes row at 09:00 and a Prime row without a next run come out as
/// Hermes, automation, Prime.
#[test]
fn test2_orders_by_next_run_with_missing_last() {
    let automations = [automation("auto-1", "Daily report", Some("2026-12-07T10:00:00Z"))];
    let hermes = [row(ScheduleSource::Hermes, "hermes-job", "Hermes job", Some("2026-12-07T09:00:00Z"))];
    let prime = [row(ScheduleSource::Prime, "prime-1", "Prime heartbeat", None)];

    let merged = merged_rows(&automations, &hermes, &prime);

    let ids: Vec<&str> = merged.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["hermes-job", "auto-1", "prime-1"]);
    assert_eq!(merged[1].source, ScheduleSource::Automation);
    assert_eq!(merged[1].schedule, "0 10 * * *");
}

/// Equal next runs (and both missing) are ordered by label.
#[test]
fn ties_are_ordered_by_label() {
    let automations = [automation("b", "Beta", None), automation("a", "Alpha", None)];
    let hermes = [row(ScheduleSource::Hermes, "h", "Gamma", Some("2026-12-07T09:00:00Z"))];
    let prime = [row(ScheduleSource::Prime, "p", "Delta", Some("2026-12-07T09:00:00Z"))];

    let labels: Vec<String> =
        merged_rows(&automations, &hermes, &prime).into_iter().map(|r| r.label).collect();

    assert_eq!(labels, ["Delta", "Gamma", "Alpha", "Beta"]);
}

/// An automation without cron is listed as on demand, paused follows `enabled`, and an empty input gives an empty list.
#[test]
fn on_demand_and_paused_rows() {
    let mut paused = automation("off", "Paused", None);
    paused.enabled = false;
    paused.cron = None;

    let merged = merged_rows(&[paused], &[], &[]);

    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].schedule, "on demand");
    assert!(merged[0].paused);
    assert_eq!(merged_rows(&[], &[], &[]).len(), 0);
}
