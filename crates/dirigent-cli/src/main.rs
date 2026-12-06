//! The `dirigent` command-line client (PLAT-04). Operator commands stay on `dirigent-server` (D8).
//!
//! Only the shell lives here: flags, config resolution and exit codes. `ask` (PI16) and `attach` (PI18) come later.
// The config, token and exit modules have no caller until `ask` and `attach` land (PI16, PI18).
#![allow(dead_code)]

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod config;
mod exit;
mod token;

use exit::Exit;

/// Command-line client for a running Dirigent server.
#[derive(Debug, Parser)]
#[command(name = "dirigent", version, about = "Command-line client for a running Dirigent server")]
struct Cli {
    /// Server base URL (overrides `DIRIGENT_URL`).
    #[arg(long, global = true, value_name = "URL")]
    url: Option<String>,
    /// File holding the access token, mode 0600 (used when `DIRIGENT_TOKEN` is unset).
    #[arg(long, global = true, value_name = "PATH")]
    token_file: Option<PathBuf>,
    /// The command to run.
    #[command(subcommand)]
    command: Command,
}

/// Subcommands. `ask` and `attach` are added by later tasks.
#[derive(Debug, Subcommand)]
enum Command {
    /// Print the client version.
    Version,
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            let code = if err.use_stderr() { Exit::Usage } else { Exit::Completed };
            let _ = err.print();
            return code.into();
        }
    };
    let code = match cli.command {
        Command::Version => {
            let _ = writeln!(std::io::stdout(), "dirigent {}", env!("CARGO_PKG_VERSION"));
            Exit::Completed
        }
    };
    code.into()
}
