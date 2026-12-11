//! The ACP driver: runs agents that speak the Agent Client Protocol over stdio, one agent process per session.
//!
//! [`AcpDriver::start_session`] starts a fresh agent process for every session and hands it to an actor task. The
//! actor translates commands and [`dirigent_acp::AcpEvent`]s into the event contract documented in the crate root.
//! A crash of one agent process ends only its own session.
//!
//! Host features beyond the baseline (wave 6): `fs/read_text_file` is answered from the
//! session workspace; `fs/write_text_file` asks through the ordinary permission path
//! before anything is written. Steering a running turn is a side prompt (second
//! `session/prompt`, like Hermes' `/steer`); sub-agent messages sent as
//! `_meta.dirigent` `subagent_message` chunks arrive as their own
//! [`dirigent_types::SessionEventKind::SubagentMessage`] lines. `SessionCommand::Healthcheck`
//! sends one untyped `dirigent/ping` round trip: agents that know the method answer it,
//! all others answer an error, which the driver reports honestly as `Unsupported` —
//! never as a failed session. What a generic ACP agent does *not* get from Dirigent:
//! spawning sub-agents or waves from the host (there is no ACP method for it; that
//! stays the agent's own job), and browser/voice panels belong to the server, not to
//! this driver.
//!
//! Host limits (verified 2026-12-10, wave 6.5/final):
//! - No host-spawned sub-agents or waves over ACP: ACP has no spawn method. Delegation
//!   exists server-side (`dirigent_sched::DelegationService`, depth-configurable), but a
//!   generic ACP lead cannot ask the host to spawn — it spawns inside its own process.
//! - No checkpoint/assistant UI: workspace checkpoints (`dirigent_server::checkpoints`)
//!   and personal assistants (settings store) are server APIs today; the workbench has
//!   neither a checkpoint panel nor a composer picker for assistants. Both are
//!   documented TODOs at their call sites, not half-wired UI.
//! - Remote control needs no extra bridge: every `/api/v1` route sits behind the
//!   pairing-token guard, the event WebSocket streams all session events to any
//!   authenticated view, and stop/approve are the ordinary cancel + permission routes
//!   (plus `/api/v1/delegations/{id}/stop`). A second view therefore stops a turn
//!   (`session/cancel`) and answers approvals through the same paths — there is no
//!   unauthenticated control surface and none was added.
//! - Handoff/detach: sessions already live server-side without a browser (archive
//!   stops the agent; the session row and transcript persist for resume). There is no
//!   "detach to a cloud pool" — the local server *is* the pool; nothing was faked.
//! - Computer use is fully wired and sandbox-gated end to end (panel, routes,
//!   `dirigent_desktop::Gate`): frames and input only exist inside the sandbox image,
//!   and a host build answers `Unavailable`. Nothing to add without weakening the gate.
//! - Agent answers render Markdown including tables (`ENABLE_TABLES`); there is no
//!   card/chart block format in the agent output contract, so no card component was
//!   invented — a format change would have to arrive with the agents first.

pub(crate) mod actor;

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use dirigent_acp::{AcpError, AcpSession, AcpSessionConfig, AgentCommand, AttachedStream, ResumeOutcome};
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

/// Starts the agent somewhere other than a child process of this server (for example in a sandbox container) and
/// hands back its byte streams.
pub trait Attach: Send + Sync {
    /// Runs `command` for a session in `cwd` and returns the streams of the running agent.
    ///
    /// # Errors
    ///
    /// The reason the agent could not be started; it becomes the failure of the session start.
    fn attach<'a>(
        &'a self,
        command: &'a AgentCommand,
        cwd: &'a Path,
    ) -> BoxFuture<'a, Result<AttachedStream, DriverError>>;
}

/// Runs an ACP agent. Every session gets its own agent process.
pub struct AcpDriver {
    config: AcpAgentConfig,
    attach: Option<Arc<dyn Attach>>,
    /// Whether sessions offer host file access. `false` for a remotely wrapped agent (ssh/docker exec
    /// from the catalog quirks): sessions then run with a remote working directory and no advertised
    /// client file system — file calls are answered as unsupported instead of being served from the
    /// local disk under a far-side path. Set from the resolved launch, see [`AcpDriver::with_client_fs`].
    client_fs: bool,
}

impl std::fmt::Debug for AcpDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpDriver")
            .field("config", &self.config)
            .field("attached", &self.attach.is_some())
            .field("client_fs", &self.client_fs)
            .finish()
    }
}

impl AcpDriver {
    /// A driver for the agent described by `config`. Creating it starts no process.
    #[must_use]
    pub fn new(config: AcpAgentConfig) -> Self {
        Self { config, attach: None, client_fs: true }
    }

    /// A driver whose agents are started by `attach` instead of as child processes. Creating it starts nothing.
    #[must_use]
    pub fn with_attach(config: AcpAgentConfig, attach: Arc<dyn Attach>) -> Self {
        Self { config, attach: Some(attach), client_fs: true }
    }

    /// Sets whether sessions offer host file access, see the `client_fs` field. The catalog directory
    /// passes the resolved launch's `client_fs` here so a wrapper's quirk is honoured at start instead
    /// of being resolved and dropped.
    #[must_use]
    pub fn with_client_fs(mut self, client_fs: bool) -> Self {
        self.client_fs = client_fs;
        self
    }
}

impl AgentDriver for AcpDriver {
    fn info(&self) -> &AgentInfo {
        &self.config.info
    }

    fn start_session(&self, params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(start(&self.config, self.attach.as_deref(), self.client_fs, params))
    }
}

/// Starts the agent process, sends the session's initial state and spawns its actor.
///
/// `client_fs = false` marks the agent as remotely wrapped: the working directory is a far-side path (no
/// local existence check, which would fail — or worse, pass by coincidence — against the wrong disk), the
/// ACP session starts with `remote_cwd`, and no host file system is advertised. With an attach stream
/// (sandbox container) the workspace is mounted, so local paths and host file access stay as they are.
async fn start(
    config: &AcpAgentConfig,
    attach: Option<&dyn Attach>,
    client_fs: bool,
    params: StartSession,
) -> Result<SessionHandle, DriverError> {
    let remote = !client_fs && attach.is_none();
    if !remote {
        let cwd_is_dir = tokio::fs::metadata(&params.cwd).await.is_ok_and(|meta| meta.is_dir());
        if !cwd_is_dir {
            return Err(DriverError::Spawn(format!(
                "working directory does not exist: {}",
                params.cwd.display()
            )));
        }
    }
    let mut command = config.command.clone();
    command.env.extend(params.env);
    let mut session_config = AcpSessionConfig::new(command, params.cwd).with_client_fs(!remote);
    let started = if let Some(attach) = attach {
        let stream = attach.attach(&session_config.command, &session_config.cwd).await?;
        session_config.resume_session = params.resume.map(|binding| binding.agent_session_id);
        AcpSession::start_stream(session_config, stream).await
    } else {
        match params.resume {
            Some(binding) => AcpSession::start_resuming(session_config, binding.agent_session_id).await,
            None => AcpSession::start(session_config).await,
        }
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
