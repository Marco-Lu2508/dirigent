//! The `dirigent-cli` command-line client (PLAT-04). Operator commands stay on `dirigent-server` (D8).
//!
//! Only the shell lives here: flags, config resolution and exit codes. `ask` (PI16) and `attach` (PI18) are the
//! streaming commands.
// The token module has no caller outside the tests that path-include it.
#![allow(dead_code)]

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod ask;
mod attach;
mod client;
mod config;
mod exit;
mod output;
mod token;

#[cfg(test)]
mod help_tests;

use exit::Exit;

/// Long help of the top-level command: what the client is, its environment and where the exit codes are.
const LONG_ABOUT: &str = "Command-line client for a running Dirigent server.

The client talks to the server over HTTP with an access token. It runs no agents itself and has no operator
commands: pairing, token rotation and agent management stay on `dirigent-server`. See docs/cli.md.

Environment:
  DIRIGENT_URL     server base URL, used when --url is not given
  DIRIGENT_TOKEN   access token, used when --token-file is not given (never a command-line argument)

Exit codes: 0 completed, 1 agent error, 2 usage, 3 server unreachable, 4 permission request denied.";

/// Examples shown after the top-level help.
const EXAMPLES: &str = "Examples:
  git diff | dirigent-cli ask -a codex \"review this\"
  dirigent-cli --token-file ~/.config/dirigent/token attach SESSION_ID --from 1 --json";

/// Long help of `ask`.
const ASK_LONG: &str = "Sends one prompt to one agent and follows the events of its turn. The assistant text goes to
stdout; progress goes to stderr. Without a PROMPT argument, or with `-`, the prompt is read from a non-terminal stdin
(at most 1 MiB). Piped text is appended after the PROMPT argument when both are given.

Permission requests are denied (`--auto-deny` is the only mode: there is no interactive prompt). A denied request
ends the command with exit code 4.";

/// Long help of `attach`.
const ATTACH_LONG: &str = "Replays a session's events from a sequence cursor, then follows them live until the session
is idle or Ctrl-C. `--from N` prints event N first. A dropped connection is resumed from the last printed event, at
most 5 times, then the command exits with code 3.";

/// Command-line client for a running Dirigent server.
#[derive(Debug, Parser)]
#[command(
    name = "dirigent-cli",
    version,
    about = "Command-line client for a running Dirigent server",
    long_about = LONG_ABOUT,
    after_help = EXAMPLES
)]
struct Cli {
    /// Server base URL, for example `http://127.0.0.1:3080` (overrides `DIRIGENT_URL`).
    #[arg(long, global = true, value_name = "URL")]
    url: Option<String>,
    /// File holding the access token, mode 0600 (used when `DIRIGENT_TOKEN` is unset).
    #[arg(long, global = true, value_name = "PATH")]
    token_file: Option<PathBuf>,
    /// The command to run.
    #[command(subcommand)]
    command: Command,
}

/// Subcommands.
#[derive(Debug, Subcommand)]
enum Command {
    /// Ask one agent a question and print the answer.
    #[command(long_about = ASK_LONG)]
    Ask(ask::AskArgs),
    /// Replay a session's events from a sequence number, then follow them live until it is idle or Ctrl-C.
    #[command(long_about = ATTACH_LONG)]
    Attach(attach::AttachArgs),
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
            let _ = writeln!(std::io::stdout(), "dirigent-cli {}", env!("CARGO_PKG_VERSION"));
            Exit::Completed
        }
        Command::Ask(args) => match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime.block_on(ask::run(args, cli.url, cli.token_file)),
            Err(err) => {
                let _ = writeln!(std::io::stderr(), "dirigent: cannot start runtime: {err}");
                Exit::Unreachable
            }
        },
        Command::Attach(args) => match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime.block_on(attach::run(args, cli.url, cli.token_file)),
            Err(err) => {
                let _ = writeln!(std::io::stderr(), "dirigent: cannot start runtime: {err}");
                Exit::Unreachable
            }
        },
    };
    code.into()
}
