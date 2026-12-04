//! `dirigent agents login <id>`: runs a terminal sign-in flow of the entry on this terminal.

use clap::Args;
use dirigent_catalog::preflight::login_options;
use dirigent_catalog::{LoginCommand, LoginLimits, LoginRunner};
use dirigent_types::{LoginEvent, LoginKind};
use tokio::sync::mpsc;

use super::{AgentsEnv, Terminal};

/// Arguments of `agents login`.
#[derive(Debug, Args)]
pub struct LoginArgs {
    /// The agent to sign in.
    pub id: String,
    /// The flow to run (an id from `auth.terminal`); default: the first flow that does not need a full terminal.
    #[arg(long)]
    pub flow: Option<String>,
}

/// Runs the sign-in. Its output goes to the terminal, lines typed on standard input go to the program. Returns 0
/// when the sign-in succeeded.
pub(super) async fn login(args: &LoginArgs, env: &AgentsEnv, term: &mut Terminal<'_>) -> anyhow::Result<u8> {
    let (spec, state) = env.find(&args.id)?;
    let installed = env.installer.installed(&spec.id);
    let launch = env.resolver.resolve(spec, state, installed.as_ref(), env.secrets.as_ref())?;
    let options = login_options(spec, &[]);
    let flow = spec
        .auth
        .terminal
        .iter()
        .find(|f| args.flow.as_ref().map_or(!f.tui, |want| *want == f.id))
        .ok_or_else(|| {
            let docs = spec.auth.docs.clone().unwrap_or_else(|| spec.links.docs.clone());
            let terminal = options.iter().filter(|o| matches!(o.kind, LoginKind::Terminal)).count();
            anyhow::anyhow!(
                "{} has no terminal sign-in to run here ({terminal} declared); see {docs}",
                spec.id
            )
        })?;
    let mut line_args = if flow.replace_launch_args { Vec::new() } else { launch.command.args.clone() };
    line_args.extend(flow.args.iter().cloned());
    if flow.tui {
        writeln!(term.err, "this sign-in needs a full terminal; run it yourself:")?;
        writeln!(term.out, "{} {}", launch.command.program, line_args.join(" "))?;
        return Ok(1);
    }
    let command = LoginCommand {
        login_id: format!("cli-{}", spec.id),
        program: launch.command.program.clone().into(),
        args: line_args,
        env: launch.command.env.clone(),
        cwd: std::env::temp_dir(),
    };
    let (events, mut received) = mpsc::channel(64);
    let handle = LoginRunner::new(LoginLimits::default()).start(command, events).await?;
    let mut input = term.input.take();
    let mut ok = false;
    loop {
        tokio::select! {
            event = received.recv() => match event {
                Some(LoginEvent::Output { text, .. }) => write!(term.out, "{text}")?,
                Some(LoginEvent::Link { url, .. }) => writeln!(term.out, "open this link: {url}")?,
                Some(LoginEvent::Finished { ok: done, message, .. }) => {
                    ok = done;
                    writeln!(term.err, "{message}")?;
                }
                None => break,
            },
            Some(line) = recv_line(&mut input) => {
                if let Err(err) = handle.send_line(&line).await {
                    writeln!(term.err, "input refused: {err}")?;
                }
            }
        }
    }
    Ok(u8::from(!ok))
}

/// The next typed line, or never when no input is attached or it has ended.
async fn recv_line(input: &mut Option<mpsc::Receiver<String>>) -> Option<String> {
    if let Some(rx) = input {
        if let Some(line) = rx.recv().await {
            return Some(line);
        }
        *input = None;
    }
    std::future::pending().await
}
