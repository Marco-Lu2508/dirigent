//! `dirigent agents check`.

use clap::Args;
use dirigent_catalog::{InstallOptions, NoEvents};
use dirigent_types::catalog::{AgentStatus, Availability, CheckStatus, PreflightLevel};
use dirigent_types::{AgentSpec, AgentState};
use serde::Serialize;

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
pub(super) async fn check(args: &CheckArgs, env: &AgentsEnv, term: &mut Terminal<'_>) -> anyhow::Result<u8> {
    let selected = env.select(args.all, &args.ids)?;
    let level = level_of(args.level);
    let mut rows = Vec::new();
    let mut failed = 0_usize;
    for (spec, state) in &selected {
        let (status, install_error) = checked(env, spec, state, level, args.install).await;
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
    }
    table(term.out, &rows)?;
    writeln!(term.err, "{} of {} agents passed", selected.len() - failed, selected.len())?;
    Ok(u8::from(failed > 0))
}

/// Runs the check; with `install`, installs a missing entry first. Returns the status and the install error.
async fn checked(
    env: &AgentsEnv,
    spec: &AgentSpec,
    state: &AgentState,
    level: PreflightLevel,
    install: bool,
) -> (AgentStatus, Option<String>) {
    let mut status = env.preflight.run(spec, state, level).await;
    let missing = matches!(status.availability, Availability::NeedsInstall | Availability::NeedsRuntime);
    if !(install && missing && !spec.install.is_empty()) {
        return (status, None);
    }
    match env.installer.install(spec, InstallOptions::default(), None, &NoEvents).await {
        Ok(_) => {
            status = env.preflight.run(spec, state, level).await;
            (status, None)
        }
        Err(err) => (status, Some(format!("install failed: {err}"))),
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
