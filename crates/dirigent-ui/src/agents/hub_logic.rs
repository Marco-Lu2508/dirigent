//! Pure logic of the agents hub additions (Dir8): the preflight depth choices and result lines, the probe-session
//! controls summary, the install-job labels and the sandbox summary. No DOM here; the view in `view`/`hub` and
//! `tests/agents_hub_logic.rs` run it natively.
//!
//! The server (`dirigent-server/src/catalog`) is the authority: preflight returns the agent's full status,
//! controls returns what a probe session offers, and the sandbox check returns one `CheckItem` per finding. This
//! module only labels and orders what the server sent; a failed check stays a failed check in the text.

use dirigent_protocol::api::SandboxStatus;
use dirigent_types::{
    AgentStatus, AuthState, Availability, CheckItem, CheckStatus, ControlKind, ControlValue, Fix, JobKind,
    JobPhase, JobState, JobView, PreflightLevel, SessionControls,
};

/// The preflight depths the page offers, in display order.
pub const PREFLIGHT_LEVELS: [PreflightLevel; 4] =
    [PreflightLevel::Local, PreflightLevel::Probe, PreflightLevel::Handshake, PreflightLevel::Session];

/// Label of a preflight depth.
#[must_use]
pub fn level_label(level: PreflightLevel) -> &'static str {
    match level {
        PreflightLevel::Local => "Local (files and runtimes)",
        PreflightLevel::Probe => "Probe (--version)",
        PreflightLevel::Handshake => "Handshake (ACP initialize)",
        PreflightLevel::Session => "Session (probe session)",
    }
}

/// Label of an availability.
#[must_use]
pub fn availability_label(availability: Availability) -> &'static str {
    match availability {
        Availability::Ready => "Ready",
        Availability::NeedsInstall => "Not installed",
        Availability::NeedsRuntime => "Needs runtime",
        Availability::Unsupported => "Unsupported",
        Availability::Broken => "Broken",
    }
}

/// Label of a sign-in state.
#[must_use]
pub fn auth_label(auth: AuthState) -> &'static str {
    match auth {
        AuthState::Unknown => "Sign-in not checked",
        AuthState::NotRequired => "No sign-in needed",
        AuthState::Authenticated => "Signed in",
        AuthState::Unauthenticated => "Not signed in",
    }
}

/// Label of one health check outcome.
#[must_use]
pub fn check_status_label(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Pass => "Passed",
        CheckStatus::Warn => "Warning",
        CheckStatus::Fail => "Failed",
        CheckStatus::Skip => "Not run",
    }
}

/// Text of the fix a failed check offers, or `None` when it offers none.
#[must_use]
pub fn fix_label(fix: &Fix) -> String {
    match fix {
        Fix::Install => "Install the agent.".to_owned(),
        Fix::InstallRuntime { runtime } => format!("Install the {runtime} runtime."),
        Fix::OpenUrl { url } => format!("Open {url}."),
        Fix::SignIn => "Sign in to the agent.".to_owned(),
        Fix::SetEnv { name } => format!("Set the {name} environment variable."),
        Fix::Refresh => "Check again.".to_owned(),
    }
}

/// One line of a preflight result: the check id, its outcome and what it found.
#[must_use]
pub fn check_line(check: &CheckItem) -> String {
    let mut line = format!("{}: {} — {}", check.id, check_status_label(check.status), check.message);
    if let Some(fix) = &check.fix {
        line.push(' ');
        line.push_str(&fix_label(fix));
    }
    line
}

/// The lines of a preflight result: availability, sign-in, versions and every check. The server's own status is
/// shown as-is; nothing here turns a failure into a pass.
#[must_use]
pub fn preflight_lines(status: &AgentStatus) -> Vec<String> {
    let mut lines = vec![
        format!("Availability: {}", availability_label(status.availability)),
        format!("Sign-in: {}", auth_label(status.auth)),
    ];
    if let Some(version) = &status.installed_version {
        lines.push(format!("Installed version: {version}"));
    }
    if let Some(pinned) = &status.pinned_version {
        lines.push(format!("Pinned version: {pinned}"));
    }
    if let Some(offer) = &status.update {
        lines.push(format!(
            "Update available: {} ({})",
            offer.version,
            if offer.reviewed { "reviewed" } else { "not reviewed" }
        ));
    }
    lines.extend(status.checks.iter().map(check_line));
    lines
}

/// Label of a control kind.
#[must_use]
pub fn control_kind_label(kind: ControlKind) -> &'static str {
    match kind {
        ControlKind::Model => "Model",
        ControlKind::Reasoning => "Reasoning",
        ControlKind::Mode => "Mode",
        ControlKind::Speed => "Speed",
        ControlKind::ModelSetting => "Model setting",
        ControlKind::Other => "More",
    }
}

/// One control of a probe session as the page shows it: name, kind, current value and the number of choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlLine {
    /// Control name.
    pub name: String,
    /// Kind label.
    pub kind: &'static str,
    /// Current value as a label (the choice name for a select, On/Off for a toggle).
    pub value: String,
    /// Number of allowed values; zero for a toggle.
    pub choices: usize,
}

/// The controls summary lines of one probe session, in the order the agent reported them. An empty list is the
/// honest "the agent reports no controls" case for the view to word.
#[must_use]
pub fn control_lines(controls: &SessionControls) -> Vec<ControlLine> {
    controls
        .options
        .iter()
        .map(|option| {
            let value = match &option.value {
                ControlValue::Select(selected) => option
                    .choices
                    .iter()
                    .find(|choice| choice.value == *selected)
                    .map_or_else(|| selected.clone(), |choice| choice.name.clone()),
                ControlValue::Toggle(on) => {
                    if *on {
                        "On".to_owned()
                    } else {
                        "Off".to_owned()
                    }
                }
            };
            ControlLine {
                name: option.name.clone(),
                kind: control_kind_label(option.kind),
                value,
                choices: option.choices.len(),
            }
        })
        .collect()
}

/// Label of what a job does.
#[must_use]
pub fn job_kind_label(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Install => "Install",
        JobKind::Update => "Update",
        JobKind::Uninstall => "Uninstall",
        JobKind::Prefetch => "Prefetch",
    }
}

/// Label of a job state.
#[must_use]
pub fn job_state_label(state: JobState) -> &'static str {
    match state {
        JobState::Queued => "Queued",
        JobState::Running => "Running",
        JobState::Succeeded => "Done",
        JobState::Failed => "Failed",
        JobState::Cancelled => "Cancelled",
    }
}

/// Label of a job step.
#[must_use]
pub fn job_phase_label(phase: Option<JobPhase>) -> Option<&'static str> {
    match phase {
        Some(JobPhase::Resolve) => Some("resolving"),
        Some(JobPhase::Runtime) => Some("installing runtime"),
        Some(JobPhase::Download) => Some("downloading"),
        Some(JobPhase::Verify) => Some("verifying"),
        Some(JobPhase::Extract) => Some("unpacking"),
        Some(JobPhase::Install) => Some("installing"),
        Some(JobPhase::Scripts) => Some("running install scripts"),
        Some(JobPhase::Check) => Some("checking"),
        None => None,
    }
}

/// Whether a job can still be cancelled: only queued or running ones.
#[must_use]
pub fn cancellable(job: &JobView) -> bool {
    matches!(job.state, JobState::Queued | JobState::Running)
}

/// One summary line of a job row.
#[must_use]
pub fn job_line(job: &JobView) -> String {
    use std::fmt::Write as _;

    let mut line = format!("{} · {}", job_kind_label(job.kind), job_state_label(job.state));
    if let Some(phase) = job_phase_label(job.phase) {
        let _ = write!(line, " · {phase}");
    }
    if let Some(message) = &job.message {
        let _ = write!(line, " · {message}");
    }
    if let Some(error) = &job.error {
        let _ = write!(line, " · failed: {error}");
    }
    line
}

/// The sandbox headline, honest about failure: an unreachable endpoint or any failed check is named as failed,
/// never rounded into "ok".
#[must_use]
pub fn sandbox_headline(status: &SandboxStatus) -> String {
    if !status.endpoint_ok {
        let first = status
            .checks
            .iter()
            .find(|check| check.status == CheckStatus::Fail)
            .map_or_else(String::new, |check| format!(": {}", check.message));
        return format!("Sandbox endpoint is not reachable{first}");
    }
    if let Some(failed) = status.checks.iter().find(|check| check.status == CheckStatus::Fail) {
        return format!("Sandbox check failed: {} — {}", failed.id, failed.message);
    }
    if !status.enabled {
        return "Sandboxing is off in the settings (the endpoint answers)".to_owned();
    }
    "Sandbox endpoint answers; checks passed".to_owned()
}

/// The detail lines of a sandbox status: the settings flag, every check and every container.
#[must_use]
pub fn sandbox_lines(status: &SandboxStatus) -> Vec<String> {
    let mut lines = vec![format!("Enabled in settings: {}", if status.enabled { "yes" } else { "no" })];
    lines.extend(status.checks.iter().map(check_line));
    lines
}

/// Title and body of the remove confirmation dialog. An editable (user-added) agent is removed from the catalog;
/// a built-in or file agent is only disabled, exactly as the server does it.
#[must_use]
pub fn remove_text(name: &str, editable: bool) -> (String, String) {
    if editable {
        (
            format!("Remove {name}?"),
            "This removes the agent from the catalog and deletes its stored definition and secrets. \
             Sessions already started are not affected."
                .to_owned(),
        )
    } else {
        (
            format!("Disable {name}?"),
            "Built-in agents are only disabled, not removed: the agent stops being offered for new sessions \
             but stays in the catalog."
                .to_owned(),
        )
    }
}
