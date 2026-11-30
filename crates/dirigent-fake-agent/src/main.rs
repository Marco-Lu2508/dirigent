//! `dirigent-fake-agent`: a scripted ACP v1 agent over stdio, used by tests. Never calls a model.

mod agent;
mod controls;
mod handlers;
mod legacy;
mod login;
mod runner;
mod scenario;
mod session;
mod steps;

use std::path::PathBuf;

use anyhow::Context;
use scenario::Scenario;

/// Environment variable that names a scenario file when `--script` is not given.
const SCRIPT_ENV: &str = "DIRIGENT_FAKE_SCRIPT";

/// Parses `--script <path>` from the command line, falling back to the environment.
fn script_path(args: &[String]) -> anyhow::Result<Option<PathBuf>> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--script" {
            let value = iter.next().context("--script needs a path argument")?;
            return Ok(Some(PathBuf::from(value)));
        }
        if let Some(value) = arg.strip_prefix("--script=") {
            return Ok(Some(PathBuf::from(value)));
        }
    }
    Ok(std::env::var_os(SCRIPT_ENV).map(PathBuf::from))
}

/// Runs `--login`: reads the code from stdin and exits with the login result.
fn run_login(args: &[String]) -> anyhow::Result<i32> {
    let state_file = match script_path(args)? {
        Some(path) => Scenario::load(&path)?.auth.and_then(|a| a.state_file),
        None => None,
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut out = std::io::stdout().lock();
    Ok(login::run(state_file.as_deref(), &mut input, &mut out)?)
}

/// Starts the agent: loads the scenario (or the echo default) and serves ACP on stdio.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--login") {
        std::process::exit(run_login(&args)?);
    }
    let scenario = match script_path(&args)? {
        Some(path) => Scenario::load(&path)?,
        None => Scenario::echo(),
    };
    agent::serve(scenario).await.map_err(|error| anyhow::anyhow!("ACP connection failed: {error}"))
}
