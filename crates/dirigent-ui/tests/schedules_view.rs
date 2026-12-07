//! `CS13a` acceptance tests: the pure logic of the schedules screen, run natively. The modules are included by path, as
//! `forge_ui.rs` includes its own. DOM and component code is only compiled for wasm32, not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/schedules/logic.rs"]
mod logic;
#[path = "../src/schedules/zones.rs"]
mod zones;

use dirigent_types::{AgentBinding, RunState, ScheduleRow, ScheduleSource};
use logic::{FormDraft, FormError, badge, row_view, run_chip, sort_rows, source_error_banner, submit_model};

fn row(source: ScheduleSource, id: &str, next: Option<&str>, paused: bool) -> ScheduleRow {
    ScheduleRow {
        source,
        id: id.to_owned(),
        label: format!("job {id}"),
        schedule: "30 2 * * *".to_owned(),
        next_run_utc: next.map(str::to_owned),
        paused,
    }
}

fn draft(prompt_len: usize) -> FormDraft {
    FormDraft {
        id: None,
        name: "nightly".to_owned(),
        prompt: "x".repeat(prompt_len),
        agent: AgentBinding::default(),
        cwd: "/srv/project".to_owned(),
        zone: "Europe/Berlin".to_owned(),
        cron: "30 2 * * *".to_owned(),
        enabled: true,
    }
}

/// Acceptance 1: three rows in `next_run_utc` order; the paused row shows the text `Paused`, not only a colour.
#[test]
fn list_sorts_by_next_run_and_paused_row_shows_text() {
    let mut rows = vec![
        row(ScheduleSource::Hermes, "h", Some("2026-12-08T01:30:00Z"), false),
        row(ScheduleSource::Automation, "a1", Some("2026-12-07T10:00:00Z"), false),
        row(ScheduleSource::Automation, "a2", Some("2026-12-09T09:00:00Z"), true),
    ];
    sort_rows(&mut rows);
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["a1", "h", "a2"]);
    let paused = row_view(&rows[2]);
    assert_eq!(paused.status, Some("Paused"));
    assert_eq!(row_view(&rows[0]).status, None);
}

/// Rows without a next fire go last.
#[test]
fn rows_without_next_fire_sort_last() {
    let mut rows = vec![
        row(ScheduleSource::Prime, "p", None, false),
        row(ScheduleSource::Automation, "a", Some("2026-12-07T10:00:00Z"), false),
    ];
    sort_rows(&mut rows);
    assert_eq!(rows[0].id, "a");
    assert_eq!(row_view(&rows[1]).next_run, "No next run");
}

/// Acceptance 2: a failed `prime` source produces a banner that names `prime`; the other sources keep their rows.
#[test]
fn source_error_banner_names_the_source() {
    let banner = source_error_banner(ScheduleSource::Prime);
    assert!(banner.contains("prime"), "banner was: {banner}");
    assert!(!banner.contains("hermes"));
}

/// Acceptance 3: cron `30 2 * * *` and zone `Europe/Berlin` make the request body with that zone and cron.
#[test]
fn form_submit_builds_the_draft_shape() {
    let body = submit_model(&draft(10)).expect("valid draft");
    assert_eq!(body.zone, "Europe/Berlin");
    assert_eq!(body.cron.as_deref(), Some("30 2 * * *"));
    assert_eq!(body.name, "nightly");
    assert!(body.enabled);
    assert_eq!(body.id, None);
}

/// Acceptance 3 (continued): a prompt over 20,000 characters is refused on the client, so no request is sent.
#[test]
fn oversized_prompt_is_refused_without_a_request() {
    assert_eq!(submit_model(&draft(20_001)), Err(FormError::Prompt));
    assert_eq!(FormError::Prompt.message(), "The prompt must be 1 to 20,000 characters.");
    assert!(submit_model(&draft(20_000)).is_ok());
}

/// An empty cron field becomes `None` (on demand only), not an empty string.
#[test]
fn empty_cron_means_on_demand() {
    let mut d = draft(5);
    d.cron = "   ".to_owned();
    assert_eq!(submit_model(&d).expect("valid").cron, None);
}

/// Acceptance 6 ([M]): the Hermes row carries the `hermes` badge, never `automation`.
#[test]
fn hermes_row_shows_the_hermes_badge() {
    let hermes = row(ScheduleSource::Hermes, "h", None, false);
    assert_eq!(badge(hermes.source), "hermes");
    assert_eq!(row_view(&hermes).badge, "hermes");
    assert!(!row_view(&hermes).show_zone, "Hermes rows never show a zone (risk R1)");
}

/// Run state chips carry text for every state.
#[test]
fn run_chips_carry_text() {
    assert_eq!(run_chip(RunState::Running), "running");
    assert_eq!(run_chip(RunState::Succeeded), "succeeded");
    assert_eq!(run_chip(RunState::Failed), "failed");
    assert_eq!(run_chip(RunState::Interrupted), "interrupted");
    assert_eq!(run_chip(RunState::Skipped), "skipped");
}

/// The zone picker lists the fixed zones, and Europe/Berlin is one of them.
#[test]
fn zone_list_is_fixed_and_contains_berlin() {
    assert!(zones::ZONES.contains(&"Europe/Berlin"));
    assert!(!zones::ZONES.contains(&"Mars/Olympus"));
    assert_eq!(zones::ZONES.len(), zones::ZONES.iter().collect::<std::collections::BTreeSet<_>>().len());
}
