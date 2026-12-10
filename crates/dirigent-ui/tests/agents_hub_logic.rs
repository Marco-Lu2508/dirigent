//! Dir8 acceptance tests: the pure logic of the agents hub additions (preflight lines, controls summary, job
//! labels, sandbox headline, remove dialog text), run natively. The logic module is included by path, as
//! `assistants_view.rs` does. The Leptos view is wasm32-only and not executed here.
#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/agents/hub_logic.rs"]
mod logic;

use dirigent_protocol::api::SandboxStatus;
use dirigent_types::{
    AgentId, AgentStatus, AuthState, Availability, CheckItem, CheckStatus, ControlChoice, ControlKind,
    ControlOption, ControlSource, ControlValue, Fix, JobKind, JobPhase, JobState, JobView, SessionControls,
};
use logic::{
    cancellable, check_line, control_lines, job_line, preflight_lines, remove_text, sandbox_headline,
    sandbox_lines,
};

fn check(id: &str, status: CheckStatus, message: &str, fix: Option<Fix>) -> CheckItem {
    CheckItem { id: id.to_owned(), status, message: message.to_owned(), fix }
}

fn status(availability: Availability, checks: Vec<CheckItem>) -> AgentStatus {
    AgentStatus {
        agent_id: AgentId::new("demo"),
        availability,
        auth: AuthState::Unauthenticated,
        origin: None,
        installed_version: Some("1.0".to_owned()),
        pinned_version: None,
        update: None,
        methods: vec![],
        checks,
        login: vec![],
        checked_at_ms: None,
    }
}

#[test]
fn preflight_lines_name_availability_sign_in_and_every_check() {
    let lines = preflight_lines(&status(
        Availability::Broken,
        vec![check("exec", CheckStatus::Fail, "not executable", Some(Fix::Install))],
    ));
    assert_eq!(lines[0], "Availability: Broken");
    assert_eq!(lines[1], "Sign-in: Not signed in");
    assert_eq!(lines[2], "Installed version: 1.0");
    assert_eq!(lines[3], "exec: Failed — not executable Install the agent.");
}

#[test]
fn a_failed_check_line_keeps_the_servers_message_and_fix() {
    let line = check_line(&check(
        "runtime",
        CheckStatus::Fail,
        "node is missing",
        Some(Fix::InstallRuntime { runtime: "Node.js".to_owned() }),
    ));
    assert_eq!(line, "runtime: Failed — node is missing Install the Node.js runtime.");
    let passing = check_line(&check("platform", CheckStatus::Pass, "supported", None));
    assert_eq!(passing, "platform: Passed — supported");
}

fn select_option() -> ControlOption {
    ControlOption {
        id: "model".to_owned(),
        name: "Model".to_owned(),
        description: None,
        kind: ControlKind::Model,
        source: ControlSource::ConfigOption,
        value: ControlValue::Select("big".to_owned()),
        choices: vec![
            ControlChoice {
                value: "small".to_owned(),
                name: "Small".to_owned(),
                description: None,
                group: None,
            },
            ControlChoice { value: "big".to_owned(), name: "Big".to_owned(), description: None, group: None },
        ],
    }
}

fn toggle_option() -> ControlOption {
    ControlOption {
        id: "fast".to_owned(),
        name: "Fast mode".to_owned(),
        description: None,
        kind: ControlKind::Speed,
        source: ControlSource::Native,
        value: ControlValue::Toggle(true),
        choices: vec![],
    }
}

#[test]
fn control_lines_resolve_choice_names_and_toggle_state() {
    let controls = SessionControls { options: vec![select_option(), toggle_option()] };
    let lines = control_lines(&controls);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].name, "Model");
    assert_eq!(lines[0].kind, "Model");
    assert_eq!(lines[0].value, "Big", "a select shows the choice name, not the raw value");
    assert_eq!(lines[0].choices, 2);
    assert_eq!(lines[1].value, "On");
    assert_eq!(lines[1].choices, 0);
}

#[test]
fn control_lines_keep_an_unknown_select_value_verbatim() {
    let mut option = select_option();
    option.value = ControlValue::Select("future-model".to_owned());
    let lines = control_lines(&SessionControls { options: vec![option] });
    assert_eq!(lines[0].value, "future-model");
}

fn job(state: JobState) -> JobView {
    JobView {
        job_id: "job-1".to_owned(),
        agent_id: AgentId::new("demo"),
        kind: JobKind::Install,
        state,
        phase: Some(JobPhase::Download),
        bytes_done: 10,
        bytes_total: Some(100),
        message: Some("fetching".to_owned()),
        error: None,
        started_at_ms: 0,
        finished_at_ms: None,
    }
}

#[test]
fn only_queued_and_running_jobs_are_cancellable() {
    assert!(cancellable(&job(JobState::Queued)));
    assert!(cancellable(&job(JobState::Running)));
    assert!(!cancellable(&job(JobState::Succeeded)));
    assert!(!cancellable(&job(JobState::Failed)));
    assert!(!cancellable(&job(JobState::Cancelled)));
}

#[test]
fn a_job_line_summarizes_kind_state_phase_and_error() {
    assert_eq!(job_line(&job(JobState::Running)), "Install · Running · downloading · fetching");
    let mut failed = job(JobState::Failed);
    failed.error = Some("network down".to_owned());
    failed.phase = None;
    failed.message = None;
    assert_eq!(job_line(&failed), "Install · Failed · failed: network down");
}

fn sandbox(enabled: bool, endpoint_ok: bool, checks: Vec<CheckItem>) -> SandboxStatus {
    SandboxStatus { enabled, endpoint_ok, checks, containers: vec![] }
}

#[test]
fn the_sandbox_headline_never_rounds_a_failure_into_ok() {
    let unreachable = sandbox(true, false, vec![check("sandbox", CheckStatus::Fail, "no engine", None)]);
    let headline = sandbox_headline(&unreachable);
    assert!(headline.contains("not reachable"), "{headline}");
    assert!(headline.contains("no engine"), "{headline}");

    let failed = sandbox(
        true,
        true,
        vec![
            check("mount", CheckStatus::Pass, "ok", None),
            check("roundtrip", CheckStatus::Fail, "container cannot see /work", None),
        ],
    );
    let headline = sandbox_headline(&failed);
    assert!(headline.starts_with("Sandbox check failed"), "{headline}");
    assert!(headline.contains("container cannot see /work"), "{headline}");

    let passing = sandbox(true, true, vec![check("mount", CheckStatus::Pass, "ok", None)]);
    assert_eq!(sandbox_headline(&passing), "Sandbox endpoint answers; checks passed");

    let off = sandbox(false, true, vec![]);
    assert!(sandbox_headline(&off).contains("off in the settings"), "{}", sandbox_headline(&off));
}

#[test]
fn sandbox_lines_lead_with_the_settings_flag() {
    let status = sandbox(true, true, vec![check("mount", CheckStatus::Warn, "slow", None)]);
    let lines = sandbox_lines(&status);
    assert_eq!(lines[0], "Enabled in settings: yes");
    assert_eq!(lines[1], "mount: Warning — slow");
}

#[test]
fn remove_text_distinguishes_removal_from_disable() {
    let (title, body) = remove_text("Demo", true);
    assert_eq!(title, "Remove Demo?");
    assert!(body.contains("removes the agent from the catalog"), "{body}");

    let (title, body) = remove_text("Demo", false);
    assert_eq!(title, "Disable Demo?");
    assert!(body.contains("only disabled, not removed"), "{body}");
}
