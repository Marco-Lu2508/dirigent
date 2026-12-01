//! The ACP driver: runs agents that speak the Agent Client Protocol over stdio, one agent process per session.
//!
//! [`AcpDriver::start_session`] starts a fresh agent process for every session and hands it to an actor task. The
//! actor translates commands and [`dirigent_acp::AcpEvent`]s into the event contract documented in the crate root.
//! A crash of one agent process ends only its own session.

mod actor;

use std::io::ErrorKind;

use dirigent_acp::{AcpError, AcpSession, AcpSessionConfig, AgentCommand, ResumeOutcome};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{AgentInfo, SessionEventKind, SessionState};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

use crate::{AgentDriver, DriverError, SessionHandle, StartSession};

/// Capacity of the command channel into a session.
const COMMAND_BUFFER: usize = 32;
/// Capacity of the event channel out of a session.
const EVENT_BUFFER: usize = 1024;
/// The notice of a resume that restored the agent's earlier context.
const RESTORED_NOTICE: &str = "Session restored: the agent resumed its earlier context.";
/// The notice of a resume that started a fresh context; the reason follows it.
const FRESH_NOTICE: &str =
    "This agent could not restore its earlier context; the conversation continues with a fresh context.";

/// Configuration of one ACP agent: its identity and the command that starts it.
#[derive(Debug, Clone)]
pub struct AcpAgentConfig {
    /// The agent as shown in the UI.
    pub info: AgentInfo,
    /// The process started for each session. Its environment is extended by [`StartSession::env`].
    pub command: AgentCommand,
}

/// Runs an ACP agent. Every session gets its own agent process.
#[derive(Debug)]
pub struct AcpDriver {
    config: AcpAgentConfig,
}

impl AcpDriver {
    /// A driver for the agent described by `config`. Creating it starts no process.
    #[must_use]
    pub fn new(config: AcpAgentConfig) -> Self {
        Self { config }
    }
}

impl AgentDriver for AcpDriver {
    fn info(&self) -> &AgentInfo {
        &self.config.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(start(&self.config, params))
    }
}

/// Starts the agent process, sends the session's initial state and spawns its actor.
async fn start(config: &AcpAgentConfig, params: StartSession) -> Result<SessionHandle, DriverError> {
    let cwd_is_dir = tokio::fs::metadata(&params.cwd).await.is_ok_and(|meta| meta.is_dir());
    if !cwd_is_dir {
        return Err(DriverError::Spawn(format!(
            "working directory does not exist: {}",
            params.cwd.display()
        )));
    }
    let mut command = config.command.clone();
    command.env.extend(params.env);
    let session_config = AcpSessionConfig::new(command, params.cwd);
    let started = match params.resume {
        Some(binding) => AcpSession::start_resuming(session_config, binding.agent_session_id).await,
        None => AcpSession::start(session_config).await,
    };
    let (session, agent_events) = started.map_err(|error| start_error(&config.command.program, error))?;

    let capabilities = session.capabilities();
    let agent_session_id = Some(session.agent_session_id().to_owned());
    let mut startup = vec![SessionEventKind::StateChanged(SessionState::Starting)];
    // Exactly one notice when the start resumed a session (event contract item 6).
    if let Some(outcome) = session.resume_outcome() {
        startup.push(SessionEventKind::ItemAdded(resume_notice(&outcome)));
    }
    // The pickers are known before the session is usable (event contract: before `Idle`).
    if let Some(controls) = session.controls() {
        startup.push(SessionEventKind::ControlsChanged(controls));
    }
    startup.push(SessionEventKind::StateChanged(SessionState::Idle));
    let (command_tx, commands) = mpsc::channel(COMMAND_BUFFER);
    let (event_tx, events) = mpsc::channel(EVENT_BUFFER);
    // The channel is empty and its receiver is alive, so these sends cannot fail.
    for kind in startup {
        if event_tx.send(kind).await.is_err() {
            return Err(DriverError::Closed);
        }
    }

    let actor = actor::Actor::new(session, agent_events, commands, event_tx);
    tokio::spawn(actor.run());
    Ok(SessionHandle { capabilities, agent_session_id, commands: command_tx, events })
}

/// The notice that tells the user how a resumed start went.
fn resume_notice(outcome: &ResumeOutcome) -> TranscriptItem {
    match outcome {
        ResumeOutcome::Restored { .. } => {
            TranscriptItem::Notice { level: NoticeLevel::Info, text: RESTORED_NOTICE.to_owned() }
        }
        ResumeOutcome::Fresh { reason } => TranscriptItem::Notice {
            level: NoticeLevel::Warning,
            text: format!("{FRESH_NOTICE} Reason: {reason}"),
        },
    }
}

/// Maps a start failure: a missing executable is reported as such, everything else as a spawn failure.
fn start_error(program: &str, error: AcpError) -> DriverError {
    match error {
        AcpError::Spawn(io) if io.kind() == ErrorKind::NotFound => DriverError::NotFound(program.to_owned()),
        AcpError::AuthRequired(methods) => DriverError::AuthRequired { methods, provider: None },
        other => DriverError::Spawn(other.to_string()),
    }
}
