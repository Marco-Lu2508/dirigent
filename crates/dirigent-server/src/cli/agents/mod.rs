//! `dirigent agents`: list, check, install, prefetch and sign in the catalog's agents from the command line.
//!
//! Every subcommand takes its data directory, seed directories and agents file from the same flags and environment
//! variables as the server (`DIRIGENT_DATA_DIR`, `DIRIGENT_SEED_DIR`, `DIRIGENT_AGENTS`) and builds the install
//! machinery the server builds, so a mirror or seed directory set in the settings applies here too. The commands
//! write to a [`Terminal`] and return the exit code, so tests drive them in process.

mod check;
mod confirm;
mod env;
mod install;
mod list;
mod login;
mod orphans;
mod prefetch;

use std::io::Write;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use dirigent_types::catalog::InstallSpec;
use tokio::sync::mpsc;

pub use check::CheckArgs;
pub use env::AgentsEnv;
pub use install::InstallArgs;
pub use login::LoginArgs;
pub use prefetch::PrefetchArgs;

/// Options shared by every `agents` subcommand, and the subcommand itself.
#[derive(Debug, Args)]
pub struct AgentsArgs {
    /// Directory for the database and the managed installs.
    #[arg(long, env = "DIRIGENT_DATA_DIR", default_value = "./data", global = true)]
    pub data_dir: PathBuf,
    /// Read-only directories that offline installs may take artifacts from (a `:`-separated list).
    #[arg(long, env = "DIRIGENT_SEED_DIR", value_delimiter = ':', global = true)]
    pub seed_dir: Vec<PathBuf>,
    /// Agents file (TOML); without it `<data_dir>/agents.toml` is used.
    #[arg(long, env = "DIRIGENT_AGENTS", global = true)]
    pub agents: Option<PathBuf>,
    /// Accept the confirmation text of this invocation's install (the entry named by `install`, or the
    /// entries `check --install` installs). Without it — and without `--confirm <id>` — a
    /// confirmation-gated install fails and names this flag; nothing is accepted silently.
    #[arg(long, global = true)]
    pub yes: bool,
    /// What to do.
    #[command(subcommand)]
    pub command: AgentsCommand,
}

/// The `agents` subcommands.
#[derive(Debug, Subcommand)]
pub enum AgentsCommand {
    /// List the catalog's agents.
    List {
        /// Print JSON instead of a table.
        #[arg(long)]
        json: bool,
    },
    /// Check agents up to a level (0 files, 1 `--version`, 2 handshake, 3 sign-in). Exits 1 when a check fails.
    /// A missing system-only entry is skipped under `--all`; `--confirm <id>` accepts an entry's install confirmation.
    Check(CheckArgs),
    /// Install the version the catalog pins. An install that needs a confirmation needs `--confirm <id>`.
    Install(InstallArgs),
    /// Download the artifacts of agents into a seed directory for offline installs.
    Prefetch(PrefetchArgs),
    /// Run an agent's terminal sign-in on this terminal.
    Login(LoginArgs),
}

/// Where a command writes, and the lines a sign-in reads.
pub struct Terminal<'a> {
    /// Results.
    pub out: &'a mut dyn Write,
    /// Progress and warnings.
    pub err: &'a mut dyn Write,
    /// Lines typed by the user, for `login`. `None` when nothing can be typed.
    pub input: Option<mpsc::Receiver<String>>,
}

/// Runs one subcommand and returns the process exit code: 0 on success, 1 when a check or fetch failed.
///
/// # Errors
///
/// Fails for a usage error (unknown agent, no ids) or an install or sign-in that cannot start.
pub async fn run(command: &AgentsCommand, env: &AgentsEnv, term: &mut Terminal<'_>) -> anyhow::Result<u8> {
    run_with_yes(command, env, term, false).await
}

/// Like [`run`], with the `--yes` decision of the invocation: accepting an install's confirmation text
/// (and, for `install --version`, an unreviewed version) must be explicit on the command line.
async fn run_with_yes(
    command: &AgentsCommand,
    env: &AgentsEnv,
    term: &mut Terminal<'_>,
    yes: bool,
) -> anyhow::Result<u8> {
    match command {
        AgentsCommand::List { json } => list::list(env, *json, term).map(|()| 0),
        AgentsCommand::Check(args) => check::check(args, env, term, yes).await,
        AgentsCommand::Install(args) => install::install(args, env, term, yes).await.map(|()| 0),
        AgentsCommand::Prefetch(args) => prefetch::prefetch(args, env, term).await,
        AgentsCommand::Login(args) => login::login(args, env, term).await,
    }
}

/// Opens the environment from the flags, wires the process's standard streams and runs the subcommand.
///
/// # Errors
///
/// As [`run`], and when the data directory cannot be opened.
pub async fn run_cli(args: AgentsArgs) -> anyhow::Result<u8> {
    let env = AgentsEnv::open(&args)?;
    let input = matches!(args.command, AgentsCommand::Login(_)).then(stdin_lines);
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr().lock());
    run_with_yes(&args.command, &env, &mut Terminal { out: &mut out, err: &mut err, input }, args.yes).await
}

/// Lines of standard input, read by a background task.
fn stdin_lines() -> mpsc::Receiver<String> {
    use tokio::io::AsyncBufReadExt as _;
    let (tx, rx) = mpsc::channel(8);
    tokio::spawn(async move {
        let mut lines = tokio::io::BufReader::new(tokio::io::stdin()).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if tx.send(line).await.is_err() {
                break;
            }
        }
    });
    rx
}

/// The name of an install method as the catalog data writes it.
pub(crate) fn method_name(method: &InstallSpec) -> &'static str {
    match method {
        InstallSpec::Binary(_) => "binary",
        InstallSpec::Npm(_) => "npm",
        InstallSpec::Uv(_) => "uv",
        InstallSpec::Script(_) => "script",
    }
}

/// The version the first versioned install method pins, if any (scripts pin none).
pub(crate) fn pinned_version(spec: &dirigent_types::AgentSpec) -> Option<String> {
    spec.install.iter().find_map(|method| match method {
        InstallSpec::Binary(b) => Some(b.version.clone()),
        InstallSpec::Npm(n) => Some(n.version.clone()),
        InstallSpec::Uv(u) => Some(u.version.clone()),
        InstallSpec::Script(_) => None,
    })
}

/// Writes rows as left-aligned columns separated by two spaces; the last column is not padded.
pub(crate) fn table(out: &mut dyn Write, rows: &[Vec<String>]) -> std::io::Result<()> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|c| rows.iter().filter_map(|r| r.get(c)).map(|s| s.chars().count()).max().unwrap_or(0))
        .collect();
    for row in rows {
        let last = row.len().saturating_sub(1);
        let line: Vec<String> = row
            .iter()
            .enumerate()
            .map(
                |(i, cell)| {
                    if i == last { cell.clone() } else { format!("{cell:<width$}", width = widths[i]) }
                },
            )
            .collect();
        writeln!(out, "{}", line.join("  ").trim_end())?;
    }
    Ok(())
}
