//! Acceptance tests for CS4: automation draft validation and the create, pause and resume rules.
#![allow(clippy::expect_used, clippy::panic)]

use chrono::{DateTime, Duration, Utc};
use dirigent_sched::SchedError;
use dirigent_sched::automation::{from_draft, pause, resume, validate};
use dirigent_types::{AgentBinding, Automation, AutomationDraft};

fn instant(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).expect("fixture instant is RFC 3339").with_timezone(&Utc)
}

/// A draft that passes every rule; tests change one field at a time.
fn valid_draft() -> AutomationDraft {
    AutomationDraft {
        id: None,
        name: "Nightly summary".to_owned(),
        prompt: "Summarise the day's commits.".to_owned(),
        agent: AgentBinding::new("agent-session-1"),
        cwd: "/opt/data/projects/example".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: Some("0 2 * * *".to_owned()),
        enabled: true,
    }
}

fn every_ten_minutes_utc() -> AutomationDraft {
    AutomationDraft { cron: Some("*/10 * * * *".to_owned()), zone: "UTC".to_owned(), ..valid_draft() }
}

fn stored_automation(enabled: bool, next: Option<String>) -> Automation {
    Automation {
        id: "auto-1".to_owned(),
        name: "Tick".to_owned(),
        prompt: "tick".to_owned(),
        agent: AgentBinding::new("agent-session-2"),
        cwd: "/opt/data/projects/example".to_owned(),
        zone: "UTC".to_owned(),
        cron: Some("*/10 * * * *".to_owned()),
        enabled,
        next_run_utc: next,
        last_run_utc: None,
    }
}

// Test 1: a valid draft validates; each broken rule fails with the right error.
#[test]
fn valid_draft_validates_and_broken_rules_fail() {
    assert!(validate(&valid_draft()).is_ok());

    let long_name = AutomationDraft { name: "n".repeat(121), ..valid_draft() };
    assert!(matches!(validate(&long_name), Err(SchedError::InvalidAutomation(_))));

    let max_name = AutomationDraft { name: "n".repeat(120), ..valid_draft() };
    assert!(validate(&max_name).is_ok());

    let empty_prompt = AutomationDraft { prompt: String::new(), ..valid_draft() };
    assert!(matches!(validate(&empty_prompt), Err(SchedError::InvalidAutomation(_))));

    let long_prompt = AutomationDraft { prompt: "p".repeat(20_001), ..valid_draft() };
    assert!(matches!(validate(&long_prompt), Err(SchedError::InvalidAutomation(_))));

    let cet = AutomationDraft { zone: "CET".to_owned(), ..valid_draft() };
    assert!(matches!(validate(&cet), Err(SchedError::InvalidZone(_))));

    let four_fields = AutomationDraft { cron: Some("0 0 * *".to_owned()), ..valid_draft() };
    assert!(matches!(validate(&four_fields), Err(SchedError::InvalidCron(_))));
}

#[test]
fn name_rules_refuse_control_characters_and_empty_names() {
    let empty = AutomationDraft { name: String::new(), ..valid_draft() };
    assert!(matches!(validate(&empty), Err(SchedError::InvalidAutomation(_))));

    let tab = AutomationDraft { name: "bad\tname".to_owned(), ..valid_draft() };
    assert!(matches!(validate(&tab), Err(SchedError::InvalidAutomation(_))));

    let newline = AutomationDraft { name: "bad\nname".to_owned(), ..valid_draft() };
    assert!(matches!(validate(&newline), Err(SchedError::InvalidAutomation(_))));
}

#[test]
fn length_counts_characters_not_bytes() {
    // 120 two-byte characters are 240 bytes but still a valid name.
    let accented = AutomationDraft { name: "é".repeat(120), ..valid_draft() };
    assert!(validate(&accented).is_ok());

    let accented_too_long = AutomationDraft { name: "é".repeat(121), ..valid_draft() };
    assert!(matches!(validate(&accented_too_long), Err(SchedError::InvalidAutomation(_))));
}

#[test]
fn cwd_must_be_absolute() {
    let relative = AutomationDraft { cwd: "projects/example".to_owned(), ..valid_draft() };
    assert!(matches!(validate(&relative), Err(SchedError::InvalidAutomation(_))));

    let empty = AutomationDraft { cwd: String::new(), ..valid_draft() };
    assert!(matches!(validate(&empty), Err(SchedError::InvalidAutomation(_))));
}

#[test]
fn cron_is_optional() {
    let on_demand = AutomationDraft { cron: None, ..valid_draft() };
    assert!(validate(&on_demand).is_ok());

    let alias = AutomationDraft { cron: Some("@daily".to_owned()), ..valid_draft() };
    assert!(matches!(validate(&alias), Err(SchedError::InvalidCron(_))));
}

// Test 2: `*/10 * * * *` at a fixed `now` gives the next multiple of 10 minutes.
#[test]
fn every_ten_minutes_fires_at_next_multiple() {
    let now = instant("2026-12-06T10:03:00Z");
    let automation = from_draft(&every_ten_minutes_utc(), now).expect("valid draft");
    assert_eq!(automation.next_run_utc.as_deref(), Some("2026-12-06T10:10:00+00:00"));
}

#[test]
fn from_draft_copies_fields_and_leaves_last_run_empty() {
    let draft = AutomationDraft { id: Some("auto-9".to_owned()), ..valid_draft() };
    let automation = from_draft(&draft, instant("2026-12-06T10:00:00Z")).expect("valid draft");
    assert_eq!(automation.id, "auto-9");
    assert_eq!(automation.name, draft.name);
    assert_eq!(automation.prompt, draft.prompt);
    assert_eq!(automation.cwd, draft.cwd);
    assert_eq!(automation.zone, draft.zone);
    assert_eq!(automation.cron, draft.cron);
    assert!(automation.enabled);
    assert_eq!(automation.last_run_utc, None);
}

// Test 3: resume after 3 days paused gives a next fire in the future of `now`, one fire, no burst.
#[test]
fn resume_after_three_days_does_not_burst() {
    let paused_at = instant("2026-12-06T10:03:00Z");
    let mut automation = from_draft(&every_ten_minutes_utc(), paused_at).expect("valid draft");
    pause(&mut automation);
    assert!(!automation.enabled);
    assert_eq!(automation.next_run_utc, None);

    let now = paused_at + Duration::days(3);
    resume(&mut automation, now).expect("resume");
    assert!(automation.enabled);

    let next = instant(automation.next_run_utc.as_deref().expect("resumed job has a next fire"));
    assert!(next > now, "next fire {next} must be after resume time {now}");
    assert!(next - now <= Duration::minutes(10), "next fire {next} must be the single next slot after {now}");
}

// Test 4: an on-demand draft (no cron) has no next run.
#[test]
fn on_demand_draft_has_no_next_run() {
    let draft = AutomationDraft { cron: None, ..valid_draft() };
    let automation = from_draft(&draft, instant("2026-12-06T10:00:00Z")).expect("valid draft");
    assert_eq!(automation.next_run_utc, None);
}

#[test]
fn disabled_draft_has_no_next_run() {
    let draft = AutomationDraft { enabled: false, ..every_ten_minutes_utc() };
    let automation = from_draft(&draft, instant("2026-12-06T10:03:00Z")).expect("valid draft");
    assert_eq!(automation.next_run_utc, None);
}

#[test]
fn from_draft_refuses_an_invalid_draft() {
    let draft = AutomationDraft { zone: "CET".to_owned(), ..valid_draft() };
    let result = from_draft(&draft, instant("2026-12-06T10:00:00Z"));
    assert!(matches!(result, Err(SchedError::InvalidZone(_))));
}

#[test]
fn resume_recomputes_from_stored_zone_and_cron() {
    let mut automation = stored_automation(false, None);
    let now = instant("2026-12-06T10:03:00Z");
    resume(&mut automation, now).expect("resume");
    assert_eq!(automation.next_run_utc.as_deref(), Some("2026-12-06T10:10:00+00:00"));
}

#[test]
fn pause_clears_next_run_and_keeps_schedule() {
    let mut automation = stored_automation(true, Some("2026-12-06T10:10:00+00:00".to_owned()));
    pause(&mut automation);
    assert!(!automation.enabled);
    assert_eq!(automation.next_run_utc, None);
    assert_eq!(automation.cron.as_deref(), Some("*/10 * * * *"));
}
