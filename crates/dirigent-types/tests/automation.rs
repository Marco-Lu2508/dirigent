//! Acceptance tests 1 and 2 of CS0 (P3 plan `P3-sched-tasks-1.md`): round trips of the automation types with hand-built
//! values, the wire names of the enums, and the golden files of `Automation` and `ScheduleRow`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Serialises `value`, decodes it again and checks that the result is equal.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

fn binding() -> AgentBinding {
    AgentBinding::new("sess-1")
}

fn automation() -> Automation {
    Automation {
        id: "auto-1".to_owned(),
        name: "Nightly tests".to_owned(),
        prompt: "Run the test suite and report failures.".to_owned(),
        agent: binding(),
        cwd: "/srv/project".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: Some("30 2 * * *".to_owned()),
        enabled: true,
        next_run_utc: Some("2027-01-01T01:30:00Z".to_owned()),
        last_run_utc: None,
    }
}

fn schedule_row() -> ScheduleRow {
    ScheduleRow {
        source: ScheduleSource::Automation,
        id: "auto-1".to_owned(),
        label: "Nightly tests".to_owned(),
        schedule: "30 2 * * *".to_owned(),
        next_run_utc: Some("2027-01-01T01:30:00Z".to_owned()),
        paused: false,
    }
}

fn draft() -> AutomationDraft {
    AutomationDraft {
        id: None,
        name: "Nightly tests".to_owned(),
        prompt: "Run the test suite and report failures.".to_owned(),
        agent: binding(),
        cwd: "/srv/project".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: None,
        enabled: true,
    }
}

#[test]
fn automation_round_trips() {
    round_trip(&automation());
}

#[test]
fn automation_draft_round_trips() {
    round_trip(&draft());
    let with_id =
        AutomationDraft { id: Some("auto-1".to_owned()), cron: Some("0 9 * * 1".to_owned()), ..draft() };
    round_trip(&with_id);
}

#[test]
fn run_state_round_trips_every_variant() {
    for state in
        [RunState::Running, RunState::Succeeded, RunState::Failed, RunState::Interrupted, RunState::Skipped]
    {
        round_trip(&state);
    }
}

#[test]
fn schedule_row_and_source_round_trip() {
    round_trip(&schedule_row());
    for source in [ScheduleSource::Automation, ScheduleSource::Hermes, ScheduleSource::Prime] {
        round_trip(&source);
    }
}

#[test]
fn enum_wire_names_are_snake_case() {
    assert_eq!(serde_json::to_string(&RunState::Interrupted).unwrap(), "\"interrupted\"");
    assert_eq!(serde_json::to_string(&RunState::Succeeded).unwrap(), "\"succeeded\"");
    assert_eq!(serde_json::to_string(&ScheduleSource::Hermes).unwrap(), "\"hermes\"");
    assert_eq!(serde_json::to_string(&ScheduleSource::Prime).unwrap(), "\"prime\"");
}

#[test]
fn golden_automation_is_byte_exact() {
    let mut expected = serde_json::to_string_pretty(&automation()).unwrap();
    expected.push('\n');
    assert_eq!(expected, include_str!("golden_automation/automation.json"));
}

#[test]
fn golden_schedule_row_is_byte_exact() {
    let mut expected = serde_json::to_string_pretty(&schedule_row()).unwrap();
    expected.push('\n');
    assert_eq!(expected, include_str!("golden_automation/schedule_row.json"));
}
