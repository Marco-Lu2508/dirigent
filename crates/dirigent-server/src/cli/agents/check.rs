//! `dirigent agents check`.

use std::io::Write;

use clap::Args;
use dirigent_types::catalog::{AgentStatus, Availability, CheckStatus, PreflightLevel};
use dirigent_types::{AgentSpec, AgentState};
use serde::Serialize;

use super::confirm::install_confirmed;
use super::orphans::detached_pids;
use super::{AgentsEnv, Terminal, table};

/// Arguments of `agents check`.
#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Check every entry.
    #[arg(long)]
    pub all: bool,
    /// Install entries that are not installed yet, then check them.
    #[arg(long)]
    pub install: bool,
    /// Accept the confirmation of this entry's install (repeatable). Confirmation is per entry; its text is echoed
    /// to stderr as `confirmed <id>: <text>`. `--yes` on the `agents` command accepts it for this invocation instead.
    #[arg(long = "confirm", value_name = "ID")]
    pub confirm: Vec<String>,
    /// How deep to check: 0 files and runtimes, 1 `--version`, 2 ACP handshake, 3 sign-in state.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u8).range(0..=3))]
    pub level: u8,
    /// The agents to check.
    pub ids: Vec<String>,
}

/// The preflight level a `--level` number names.
fn level_of(n: u8) -> PreflightLevel {
    match n {
        0 => PreflightLevel::Local,
        1 => PreflightLevel::Probe,
        2 => PreflightLevel::Handshake,
        _ => PreflightLevel::Session,
    }
}

/// The snake-case name a wire enum serialises to.
fn word<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Checks the selected entries and prints one row per entry. Returns 1 when any entry is not ready or has a
/// failed check, else 0. A signed-out agent at level 3 is reported, not failed: sign-in is the user's step.
/// With `--install`, a system-only entry that is not named on the command line is a skip row, not a failure.
pub(super) async fn check(
    args: &CheckArgs,
    env: &AgentsEnv,
    term: &mut Terminal<'_>,
    yes: bool,
) -> anyhow::Result<u8> {
    let selected = env.select(args.all, &args.ids)?;
    let level = level_of(args.level);
    let mut rows = Vec::new();
    let (mut failed, mut skipped) = (0_usize, 0_usize);
    for (spec, state) in &selected {
        let (status, install_error) = checked(env, spec, state, level, args, yes, term.err).await;
        let named = args.ids.iter().any(|id| id == spec.id.as_str());
        if args.install && spec.install.is_empty() && !named && missing(&status) {
            skipped += 1;
            rows.push(vec![
                spec.id.to_string(),
                "skip".to_owned(),
                word(&status.availability),
                "-".to_owned(),
                format!("system install needed: {}", system_hint(spec)),
            ]);
            continue;
        }
        let problems = problems(&status, install_error);
        if !problems.is_empty() {
            failed += 1;
        }
        let mut note = problems.join("; ");
        if problems.is_empty() && word(&status.auth) == "unauthenticated" {
            "signed out".clone_into(&mut note);
        }
        rows.push(vec![
            spec.id.to_string(),
            if problems.is_empty() { "ok" } else { "FAIL" }.to_owned(),
            word(&status.availability),
            status.installed_version.clone().unwrap_or_else(|| "-".to_owned()),
            note,
        ]);
        report_detached(env, spec, term.err)?;
    }
    table(term.out, &rows)?;
    let passed = selected.len() - failed - skipped;
    writeln!(term.err, "{passed} of {} agents passed, {skipped} skipped", selected.len())?;
    Ok(u8::from(failed > 0))
}

/// True when the entry is not installed (or lacks its runtime), which `--install` would repair.
fn missing(status: &AgentStatus) -> bool {
    matches!(status.availability, Availability::NeedsInstall | Availability::NeedsRuntime)
}

/// The command or the page that installs a system-only entry, for the skip row.
fn system_hint(spec: &AgentSpec) -> String {
    spec.system
        .as_ref()
        .and_then(|s| s.cmd.clone().or_else(|| s.install_url.clone()))
        .unwrap_or_else(|| "-".to_owned())
}

/// Prints one note when a process still runs from the checked agent's install directory after its probe, the way a
/// daemon the agent detached itself does. Prints nothing when none is found (Linux only).
fn report_detached(env: &AgentsEnv, spec: &AgentSpec, err: &mut dyn Write) -> anyhow::Result<()> {
    let dir = env.installer.layout().agent_dir(&spec.id);
    let pids = detached_pids(&dir);
    if !pids.is_empty() {
        let list: Vec<String> = pids.iter().map(u32::to_string).collect();
        writeln!(err, "a detached {} daemon may still run: {}", spec.id, list.join(", "))?;
    }
    Ok(())
}

/// Runs the check; with `--install`, installs a missing entry first. Returns the status and the install error.
async fn checked(
    env: &AgentsEnv,
    spec: &AgentSpec,
    state: &AgentState,
    level: PreflightLevel,
    args: &CheckArgs,
    yes: bool,
    err: &mut dyn Write,
) -> (AgentStatus, Option<String>) {
    let mut status = env.preflight.run(spec, state, level).await;
    if !(args.install && missing(&status) && !spec.install.is_empty()) {
        return (status, None);
    }
    match install_confirmed(env, spec, false, &args.confirm, yes, None, err).await {
        Ok(_) => {
            status = env.preflight.run(spec, state, level).await;
            (status, None)
        }
        Err(error) => (status, Some(format!("install failed: {error}"))),
    }
}

/// What is wrong with an entry: an install error, a status that is not ready, and every failed check.
fn problems(status: &AgentStatus, install_error: Option<String>) -> Vec<String> {
    let mut out: Vec<String> = install_error.into_iter().collect();
    let failing = status.checks.iter().filter(|c| c.status == CheckStatus::Fail);
    out.extend(failing.map(|c| format!("{}: {}", c.id, c.message)));
    if out.is_empty() && status.availability != Availability::Ready {
        out.push(format!("not ready ({})", word(&status.availability)));
    }
    out
}
