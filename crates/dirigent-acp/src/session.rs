//! The public session handle: starts the agent (a child process or an attached stream), owns its lifetime and
//! forwards calls to the connection.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_client_protocol::ByteStreams;
use agent_client_protocol::v1::schema::SessionConfigOptionValue;
use agent_client_protocol::v1::schema::{ContentBlock, TextContent};
use dirigent_types::{
    AgentCapabilities, ControlSource, ControlValue, PermissionRequestId, PromptInput, SessionControls,
    StopReason,
};
use tokio::process::{Child, Command as ProcessCommand};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use crate::actor::{Command, ControlChange};
use crate::config::{AcpSessionConfig, AgentCommand};
use crate::connection::{self, Start};
use crate::controls;
use crate::error::AcpError;
use crate::event::AcpEvent;
use crate::permissions;
use crate::prompt::build_blocks;
use crate::resume::ResumeOutcome;
use crate::shared::{InternalEvent, Shared, lock};
use crate::stderr::{self, StderrTail};
use crate::supervisor::{self, Wiring};
use crate::transport::AttachedStream;

/// Capacity of the channel that carries events to the consumer.
const EVENT_BUFFER: usize = 256;

/// Cheap to clone; all methods take `&self`. Safe to share between tasks.
#[derive(Clone)]
pub struct AcpSession {
    inner: Arc<Inner>,
}

/// State shared by all clones. Dropping the last clone kills the agent.
struct Inner {
    shared: Arc<Shared>,
    commands: mpsc::UnboundedSender<Command>,
    capabilities: AgentCapabilities,
    agent_session_id: String,
    resume: Option<ResumeOutcome>,
    process_id: Option<u32>,
    /// Sends a shutdown request to the supervisor, which acknowledges once the agent is gone.
    shutdown: std::sync::Mutex<Option<oneshot::Sender<oneshot::Sender<()>>>>,
}

impl AcpSession {
    /// Spawns the agent (cwd = `config.cwd`), sends `initialize` (protocol v1, fs read and write true, terminal
    /// false), then `session/new` with the cwd and no MCP servers.
    ///
    /// # Errors
    /// [`AcpError::Spawn`] if the working directory or the process cannot be started, and
    /// [`AcpError::Initialize`] if the handshake fails; the error includes the process exit status and the last
    /// stderr lines. The process is killed in that case.
    pub async fn start(config: AcpSessionConfig) -> Result<(AcpSession, mpsc::Receiver<AcpEvent>), AcpError> {
        // A remote working directory exists only over there (the agent checks it itself); the local command (`ssh`,
        // `docker exec`) runs in this process's own directory.
        let (cwd, spawn_dir) = if config.remote_cwd {
            (config.cwd.clone(), std::env::current_dir().map_err(AcpError::Spawn)?)
        } else {
            let cwd = tokio::fs::canonicalize(&config.cwd).await.map_err(AcpError::Spawn)?;
            (cwd.clone(), cwd)
        };
        // The agent leads its own process group (Unix), so stopping the session kills everything it started
        // that stayed in the group — MCP servers, `npx` children — not only the direct child. On Windows
        // there are no POSIX process groups; only the direct child is killed (see transport.rs).
        let child = spawn_agent(&config.command, &spawn_dir, true).await?;
        Self::start_over(&config, cwd, AttachedStream::from_child(child)?).await
    }

    /// Like [`AcpSession::start`], but restores the agent session `agent_session_id`: `session/resume` if the agent
    /// announces it, else `session/load` with the replayed history discarded, else `session/new`. An error of the
    /// restore call also falls back to `session/new`. [`AcpSession::resume_outcome`] tells which happened and
    /// [`AcpSession::agent_session_id`] is the id that runs.
    ///
    /// # Errors
    /// As [`AcpSession::start`].
    pub async fn start_resuming(
        mut config: AcpSessionConfig,
        agent_session_id: impl Into<String>,
    ) -> Result<(AcpSession, mpsc::Receiver<AcpEvent>), AcpError> {
        config.resume_session = Some(agent_session_id.into());
        Self::start(config).await
    }

    /// Like [`AcpSession::start`], for an agent that already runs at the other end of `stream` (a command in a
    /// container reached through the engine's exec stream) instead of being spawned as a child process.
    ///
    /// Only `config.cwd` is used: it is the session directory, the directory `session/new` announces and the root
    /// of the agent's file access. `config.command` is not run, and the environment of the agent is the caller's
    /// business (the `DIRIGENT_*` filtering applies to the processes this crate spawns itself).
    ///
    /// The session owns the stream from here on. The lifecycle behind it is killed on [`AcpSession::shutdown`],
    /// when the last handle is dropped, and when starting fails; its exit description becomes the reason of
    /// [`AcpEvent::Exited`]. [`AcpSession::process_id`] is `None` unless the lifecycle reports one.
    ///
    /// # Errors
    /// [`AcpError::Spawn`] if the working directory does not exist, and [`AcpError::Initialize`] if the handshake
    /// fails; the error includes the lifecycle's exit description and the last lines of the stderr stream, if any.
    /// The agent is killed in both cases.
    pub async fn start_stream(
        config: AcpSessionConfig,
        stream: AttachedStream,
    ) -> Result<(AcpSession, mpsc::Receiver<AcpEvent>), AcpError> {
        match tokio::fs::canonicalize(&config.cwd).await {
            Ok(cwd) => Self::start_over(&config, cwd, stream).await,
            Err(error) => {
                let mut lifecycle = stream.lifecycle;
                lifecycle.kill().await;
                Err(AcpError::Spawn(error))
            }
        }
    }

    /// Runs the connection and the supervisor over `stream` and waits for the handshake.
    async fn start_over(
        config: &AcpSessionConfig,
        cwd: PathBuf,
        mut stream: AttachedStream,
    ) -> Result<(AcpSession, mpsc::Receiver<AcpEvent>), AcpError> {
        let reader_ended = stream.watch_eof();
        let AttachedStream { reader, writer, stderr: stderr_pipe, lifecycle, .. } = stream;
        let process_id = lifecycle.process_id();

        let stderr_tail = Arc::new(StderrTail::default());
        let capture = stderr_pipe.map(|pipe| tokio::spawn(stderr::capture(pipe, stderr_tail.clone())));

        let (internal_tx, internal_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::channel(EVENT_BUFFER);
        tokio::spawn(forward(internal_rx, out_tx));

        let shared = Arc::new(Shared::new(internal_tx, cwd, config.client_fs && !config.remote_cwd));
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        let (ended_tx, ended_rx) = oneshot::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (finished_tx, finished_rx) = oneshot::channel();

        #[cfg(feature = "test-seams")]
        let (reader, writer) = match config.frame_observer.clone().or_else(crate::tap::global_observer) {
            Some(observer) => (
                Box::pin(crate::tap::TapRead::new(reader, observer.clone())) as crate::transport::BoxRead,
                Box::pin(crate::tap::TapWrite::new(writer, observer)) as crate::transport::BoxWrite,
            ),
            None => (reader, writer),
        };
        let transport = ByteStreams::new(writer.compat_write(), reader.compat());
        tokio::spawn(connection::run(
            transport,
            shared.clone(),
            command_rx,
            Start { load: config.load_session.clone(), resume: config.resume_session.clone() },
            ready_tx,
            ended_tx,
        ));
        let wiring =
            Wiring { shutdown: shutdown_rx, connection_ended: ended_rx, reader_ended, finished: finished_tx };
        tokio::spawn(supervisor::supervise(lifecycle, shared.clone(), stderr_tail.clone(), capture, wiring));

        let handshake = match timeout(config.handshake_timeout, ready_rx).await {
            Ok(Ok(Ok(handshake))) => handshake,
            Err(_elapsed) => {
                // Kill the agent, then report with what it said on stderr.
                let (ack_tx, ack_rx) = oneshot::channel();
                if shutdown_tx.send(ack_tx).is_ok() {
                    let _ = ack_rx.await;
                }
                let cause = format!("no handshake answer within {:?}", config.handshake_timeout);
                return Err(supervisor::handshake_failure(cause, finished_rx, &stderr_tail).await);
            }
            Ok(Ok(Err(error @ AcpError::AuthRequired(_)))) => {
                // The agent is healthy but not signed in: stop it and report the methods unchanged.
                let (ack_tx, ack_rx) = oneshot::channel();
                if shutdown_tx.send(ack_tx).is_ok() {
                    let _ = ack_rx.await;
                }
                return Err(error);
            }
            Ok(Ok(Err(error))) => {
                return Err(supervisor::handshake_failure(error.to_string(), finished_rx, &stderr_tail).await);
            }
            Ok(Err(_)) => {
                let cause = "agent connection ended during the handshake".to_owned();
                return Err(supervisor::handshake_failure(cause, finished_rx, &stderr_tail).await);
            }
        };
        let session = AcpSession {
            inner: Arc::new(Inner {
                shared,
                commands: command_tx,
                capabilities: handshake.capabilities,
                agent_session_id: handshake.session_id.0.to_string(),
                resume: handshake.resume,
                process_id,
                shutdown: std::sync::Mutex::new(Some(shutdown_tx)),
            }),
        };
        Ok((session, out_rx))
    }

    /// What the agent reported in its initialize response, mapped to Dirigent's type.
    #[must_use]
    pub fn capabilities(&self) -> AgentCapabilities {
        self.inner.capabilities
    }

    /// The agent's own id of the session: the one `session/new` returned, or the one that was loaded.
    #[must_use]
    pub fn agent_session_id(&self) -> &str {
        &self.inner.agent_session_id
    }

    /// Process id of the agent, while the process has not been reaped. Used by tests and diagnostics. `None` for a
    /// session over an attached stream whose lifecycle reports none.
    #[must_use]
    pub fn process_id(&self) -> Option<u32> {
        self.inner.process_id
    }

    /// Sends `session/prompt` with one text block and resolves when the turn ends.
    ///
    /// # Errors
    /// [`AcpError::Busy`] if a turn is already running (returned immediately), [`AcpError::Closed`] if the agent is
    /// gone, and [`AcpError::Protocol`] for other failures.
    pub async fn prompt(&self, text: String) -> Result<StopReason, AcpError> {
        self.run_turn(vec![ContentBlock::Text(TextContent::new(text))]).await
    }

    /// Sends `session/prompt` with the blocks of `input` (hidden context, text, attachments; see the crate
    /// documentation) and resolves when the turn ends.
    ///
    /// # Errors
    /// [`AcpError::Unsupported`] if the agent cannot take an attachment (nothing is sent), and the errors of
    /// [`AcpSession::prompt`].
    pub async fn prompt_input(&self, input: PromptInput) -> Result<StopReason, AcpError> {
        let blocks = build_blocks(&input, &self.inner.capabilities)?;
        self.run_turn(blocks).await
    }

    /// How the requested resume ended; `None` unless the session was started with
    /// [`AcpSession::start_resuming`].
    #[must_use]
    pub fn resume_outcome(&self) -> Option<ResumeOutcome> {
        self.inner.resume.clone()
    }

    /// Runs one turn with `blocks`.
    async fn run_turn(&self, blocks: Vec<ContentBlock>) -> Result<StopReason, AcpError> {
        let shared = &self.inner.shared;
        if shared.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Closed);
        }
        if shared.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return Err(AcpError::Busy);
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        if self.inner.commands.send(Command::Prompt { blocks, reply: reply_tx }).is_err() {
            shared.busy.store(false, Ordering::SeqCst);
            return Err(AcpError::Closed);
        }
        match reply_rx.await {
            Ok(result) => result,
            Err(_) => Err(AcpError::Closed),
        }
    }

    /// Sends `session/prompt` with one text block next to a running turn: it does not take the busy flag and
    /// produces no turn events, and the turn in progress is not affected. Used for commands an agent accepts while
    /// it works (Hermes: `/steer ...`). If no turn runs, the agent may start one; events of that turn arrive as usual.
    ///
    /// # Errors
    /// [`AcpError::Closed`] if the agent is gone, and [`AcpError::Protocol`] if the agent answers with an error.
    pub async fn side_prompt(&self, text: String) -> Result<StopReason, AcpError> {
        if self.inner.shared.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Closed);
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.inner
            .commands
            .send(Command::SidePrompt {
                blocks: vec![ContentBlock::Text(TextContent::new(text))],
                reply: reply_tx,
            })
            .map_err(|_| AcpError::Closed)?;
        reply_rx.await.unwrap_or(Err(AcpError::Closed))
    }

    /// Sends the untyped `dirigent/ping` health probe and resolves when the agent
    /// answered, answered with an error ([`AcpError::UnknownCommand`]), or is gone.
    /// Does not take the busy flag and does not affect a running turn.
    ///
    /// # Errors
    /// [`AcpError::Closed`] if the agent is gone, [`AcpError::UnknownCommand`] if it
    /// answered the probe with an error (the usual case for agents without the method).
    pub async fn healthcheck(&self) -> Result<(), AcpError> {
        if self.inner.shared.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Closed);
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.inner.commands.send(Command::Healthcheck { reply: reply_tx }).map_err(|_| AcpError::Closed)?;
        reply_rx.await.unwrap_or(Err(AcpError::Closed))
    }

    /// The latest session controls; `None` when the agent reports none.
    #[must_use]
    pub fn controls(&self) -> Option<SessionControls> {
        lock(&self.inner.shared.controls).snapshot()
    }

    /// Changes control `control_id`: `session/set_config_option` for a config option, `session/set_mode` for the
    /// modes, the untyped `session/set_model` for the legacy model list. The id and the value are checked against
    /// the latest snapshot first; when they do not fit, nothing is sent. Allowed during a turn. On success the
    /// snapshot already holds the new value and a `ControlsChanged` event has been queued if it differed.
    ///
    /// # Errors
    /// [`AcpError::Rejected`] for an unknown id, a value that is not offered, a control Dirigent cannot set, or an
    /// error answer of the agent; [`AcpError::Closed`] if the agent is gone.
    pub async fn set_control(&self, control_id: &str, value: ControlValue) -> Result<(), AcpError> {
        if self.inner.shared.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Closed);
        }
        let snapshot = self.controls().unwrap_or_default();
        let option = controls::validate(&snapshot, control_id, &value).map_err(AcpError::Rejected)?;
        let change = match (option.source, value) {
            (ControlSource::ConfigOption, ControlValue::Select(id)) => ControlChange::Config {
                id: control_id.to_owned(),
                value: SessionConfigOptionValue::value_id(id),
            },
            (ControlSource::ConfigOption, ControlValue::Toggle(on)) => ControlChange::Config {
                id: control_id.to_owned(),
                value: SessionConfigOptionValue::boolean(on),
            },
            (ControlSource::Mode, ControlValue::Select(mode)) => ControlChange::Mode(mode),
            (ControlSource::LegacyModel, ControlValue::Select(model)) => ControlChange::LegacyModel(model),
            _ => return Err(AcpError::Rejected(format!("`{control_id}` cannot be set through ACP"))),
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.inner
            .commands
            .send(Command::SetControl { change, reply: reply_tx })
            .map_err(|_| AcpError::Closed)?;
        reply_rx.await.unwrap_or(Err(AcpError::Closed))
    }

    /// Sends `session/cancel`; resolves every pending permission request as cancelled.
    ///
    /// # Errors
    /// [`AcpError::Closed`] if the agent is gone.
    pub async fn cancel(&self) -> Result<(), AcpError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.inner.commands.send(Command::Cancel { reply: reply_tx }).map_err(|_| AcpError::Closed)?;
        match reply_rx.await {
            Ok(result) => result,
            Err(_) => Err(AcpError::Closed),
        }
    }

    /// Answers a pending permission request; `None` answers "cancelled".
    ///
    /// # Errors
    /// [`AcpError::UnknownPermission`] if the id is not pending or the option was not offered by the agent.
    // The option id is owned so that the public signature matches the specified API.
    #[allow(clippy::needless_pass_by_value)]
    pub fn answer_permission(
        &self,
        id: &PermissionRequestId,
        option_id: Option<String>,
    ) -> Result<(), AcpError> {
        permissions::answer(&self.inner.shared, id, option_id.as_deref())
    }

    /// Kills the agent (the process, or through the lifecycle of an attached stream) and waits until it is gone.
    /// Idempotent: later calls return at once.
    pub async fn shutdown(&self) {
        let sender = lock(&self.inner.shutdown).take();
        if let Some(sender) = sender {
            let (ack_tx, ack_rx) = oneshot::channel();
            if sender.send(ack_tx).is_ok() {
                let _ = ack_rx.await;
            }
        }
    }
}

/// Prefix of the environment variables that belong to Dirigent itself (pairing token, settings). Agents are
/// third-party code, so no child process ever inherits a variable with this prefix.
const OWN_ENV_PREFIX: &[u8] = b"DIRIGENT_";

/// Builds the child process: working directory, environment, piped stdio, killed on drop.
///
/// Every inherited variable whose name starts with `DIRIGENT_` is removed, so an agent never sees the pairing token
/// or Dirigent's settings. The configured agent environment is applied afterwards, so an operator can still pass a
/// `DIRIGENT_*` value to an agent explicitly. All other inherited variables (PATH, HOME, provider API keys) are kept.
///
/// A spawn that fails with `ETXTBSY` is retried briefly: an executable that is still open for writing somewhere cannot
/// be executed, which happens while an upgrade replaces the agent's launcher script, and in tests when another thread
/// forks while a script is being written (the forked child holds the write descriptor until its own `exec`).
pub(crate) async fn spawn_agent(command: &AgentCommand, cwd: &Path, group: bool) -> Result<Child, AcpError> {
    const ETXTBSY: i32 = 26;
    const ATTEMPTS: u32 = 6;
    let mut attempt = 0;
    loop {
        match spawn_once(command, cwd, group) {
            Err(AcpError::Spawn(error))
                if cfg!(unix) && error.raw_os_error() == Some(ETXTBSY) && attempt + 1 < ATTEMPTS =>
            {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(10 << attempt)).await;
            }
            other => return other,
        }
    }
}

/// One spawn attempt. With `group`, the child leads a new process group whose id is its pid, so a probe can kill
/// the agent and everything it started that stayed in that group.
fn spawn_once(command: &AgentCommand, cwd: &Path, group: bool) -> Result<Child, AcpError> {
    let mut process = build_agent_command(command, cwd, std::env::vars_os());
    #[cfg(unix)]
    if group {
        process.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = group;
    process.spawn().map_err(AcpError::Spawn)
}

/// The unspawned child command; see [`spawn_agent`] for what it inherits.
fn build_agent_command<I>(command: &AgentCommand, cwd: &Path, inherited: I) -> ProcessCommand
where
    I: IntoIterator<Item = (OsString, OsString)>,
{
    let mut process = ProcessCommand::new(&command.program);
    for (key, _) in inherited {
        let name = key.as_encoded_bytes();
        let own = name.starts_with(OWN_ENV_PREFIX);
        let listed = command.env_remove_prefixes.iter().any(|prefix| name.starts_with(prefix.as_bytes()));
        if own || listed {
            process.env_remove(&key);
        }
    }
    process
        .args(&command.args)
        .envs(command.env.iter().map(|(key, value)| (key, value)))
        .current_dir(cwd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process
}

#[cfg(test)]
#[path = "session_env_tests.rs"]
mod env_tests;

/// Copies events from the internal unbounded channel to the bounded consumer channel, in order. A flush
/// marker is acknowledged once every event queued before it has been handed to the bounded channel — by
/// then the consumer's drain sees the complete tail in order (the turn-end barrier, see `Shared::flush_ack`).
async fn forward(mut from: mpsc::UnboundedReceiver<InternalEvent>, to: mpsc::Sender<AcpEvent>) {
    while let Some(item) = from.recv().await {
        match item {
            InternalEvent::Event(event) => {
                if to.send(*event).await.is_err() {
                    break;
                }
            }
            InternalEvent::Flush(ack) => {
                let _ = ack.send(());
            }
        }
    }
}
