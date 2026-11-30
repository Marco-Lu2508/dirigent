//! The ACP driver: runs agents that speak the Agent Client Protocol over stdio, one agent process per session.
//!
//! [`AcpDriver::start_session`] starts a fresh agent process for every session and hands it to an actor task. The
//! actor translates commands and [`dirigent_acp::AcpEvent`]s into the event contract documented in the crate root.
//! A crash of one agent process ends only its own session.

mod actor;

use std::io::ErrorKind;

use dirigent_acp::{AcpError, AcpSession, AcpSessionConfig, AgentCommand};
use dirigent_types::{AgentInfo, SessionEventKind, SessionState};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

use crate::{AgentDriver, DriverError, SessionHandle, StartSession};

/// Capacity of the command channel into a session.
const COMMAND_BUFFER: usize = 32;
/// Capacity of the event channel out of a session.
const EVENT_BUFFER: usize = 1024;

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
    if params.resume.is_some() {
        // Resuming through `session/load` arrives with CV-04; until then the driver says so instead of silently
        // starting a fresh session.
        return Err(DriverError::Unsupported("resuming a session".to_owned()));
    }
    let cwd_is_dir = tokio::fs::metadata(&params.cwd).await.is_ok_and(|meta| meta.is_dir());
    if !cwd_is_dir {
        return Err(DriverError::Spawn(format!(
            "working directory does not exist: {}",
            params.cwd.display()
        )));
    }
    let mut command = config.command.clone();
    command.env.extend(params.env);
    let (session, agent_events) = AcpSession::start(AcpSessionConfig { command, cwd: params.cwd })
        .await
        .map_err(|error| start_error(&config.command.program, error))?;

    let capabilities = session.capabilities();
    let (command_tx, commands) = mpsc::channel(COMMAND_BUFFER);
    let (event_tx, events) = mpsc::channel(EVENT_BUFFER);
    // The channel is empty and its receiver is alive, so these sends cannot fail.
    for state in [SessionState::Starting, SessionState::Idle] {
        if event_tx.send(SessionEventKind::StateChanged(state)).await.is_err() {
            return Err(DriverError::Closed);
        }
    }

    let actor = actor::Actor::new(session, agent_events, commands, event_tx);
    tokio::spawn(actor.run());
    // The ACP session id is not exposed by `AcpSession` yet (CV-04 adds it for resume).
    Ok(SessionHandle { capabilities, agent_session_id: None, commands: command_tx, events })
}

/// Maps a start failure: a missing executable is reported as such, everything else as a spawn failure.
fn start_error(program: &str, error: AcpError) -> DriverError {
    match error {
        AcpError::Spawn(io) if io.kind() == ErrorKind::NotFound => DriverError::NotFound(program.to_owned()),
        AcpError::AuthRequired(methods) => DriverError::AuthRequired { methods, provider: None },
        other => DriverError::Spawn(other.to_string()),
    }
}
