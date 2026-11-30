//! The public session handle: starts the agent process, owns its lifetime and forwards calls to the connection.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use agent_client_protocol::ByteStreams;
use dirigent_types::{AgentCapabilities, PermissionRequestId, StopReason};
use tokio::process::{Child, Command as ProcessCommand};
use tokio::sync::{mpsc, oneshot};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use crate::actor::Command;
use crate::config::{AcpSessionConfig, AgentCommand};
use crate::connection;
use crate::error::AcpError;
use crate::event::AcpEvent;
use crate::permissions;
use crate::shared::{Shared, lock};
use crate::stderr::{self, StderrTail};
use crate::supervisor::{self, Wiring};

/// Capacity of the channel that carries events to the consumer.
const EVENT_BUFFER: usize = 256;

/// Cheap to clone; all methods take `&self`. Safe to share between tasks.
#[derive(Clone)]
pub struct AcpSession {
    inner: Arc<Inner>,
}

/// State shared by all clones. Dropping the last clone kills the agent process.
struct Inner {
    shared: Arc<Shared>,
    commands: mpsc::UnboundedSender<Command>,
    capabilities: AgentCapabilities,
    process_id: Option<u32>,
    /// Sends a shutdown request to the supervisor, which acknowledges once the process is reaped.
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
        let cwd = tokio::fs::canonicalize(&config.cwd).await.map_err(AcpError::Spawn)?;
        let mut child = spawn_agent(&config.command, &cwd)?;
        let process_id = child.id();
        let stdin = child.stdin.take().ok_or_else(|| AcpError::Spawn(io::Error::other("no stdin pipe")))?;
        let stdout =
            child.stdout.take().ok_or_else(|| AcpError::Spawn(io::Error::other("no stdout pipe")))?;
        let stderr_pipe =
            child.stderr.take().ok_or_else(|| AcpError::Spawn(io::Error::other("no stderr pipe")))?;

        let stderr_tail = Arc::new(StderrTail::default());
        let capture = tokio::spawn(stderr::capture(stderr_pipe, stderr_tail.clone()));

        let (internal_tx, internal_rx) = mpsc::unbounded_channel();
        let (out_tx, out_rx) = mpsc::channel(EVENT_BUFFER);
        tokio::spawn(forward(internal_rx, out_tx));

        let shared = Arc::new(Shared::new(internal_tx, cwd));
        let (command_tx, command_rx) = mpsc::unbounded_channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        let (ended_tx, ended_rx) = oneshot::channel();
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (finished_tx, finished_rx) = oneshot::channel();

        let transport = ByteStreams::new(stdin.compat_write(), stdout.compat());
        tokio::spawn(connection::run(transport, shared.clone(), command_rx, ready_tx, ended_tx));
        let wiring = Wiring { shutdown: shutdown_rx, connection_ended: ended_rx, finished: finished_tx };
        tokio::spawn(supervisor::supervise(child, shared.clone(), stderr_tail.clone(), capture, wiring));

        let handshake = match ready_rx.await {
            Ok(Ok(handshake)) => handshake,
            Ok(Err(error)) => {
                return Err(supervisor::handshake_failure(error.to_string(), finished_rx, &stderr_tail).await);
            }
            Err(_) => {
                let cause = "agent connection ended during the handshake".to_owned();
                return Err(supervisor::handshake_failure(cause, finished_rx, &stderr_tail).await);
            }
        };
        let session = AcpSession {
            inner: Arc::new(Inner {
                shared,
                commands: command_tx,
                capabilities: handshake.capabilities,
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

    /// Process id of the agent, while the process has not been reaped. Used by tests and diagnostics.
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
        let shared = &self.inner.shared;
        if shared.closed.load(Ordering::SeqCst) {
            return Err(AcpError::Closed);
        }
        if shared.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return Err(AcpError::Busy);
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        if self.inner.commands.send(Command::Prompt { text, reply: reply_tx }).is_err() {
            shared.busy.store(false, Ordering::SeqCst);
            return Err(AcpError::Closed);
        }
        match reply_rx.await {
            Ok(result) => result,
            Err(_) => Err(AcpError::Closed),
        }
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

    /// Kills the agent process and waits until it is reaped. Idempotent: later calls return at once.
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
fn spawn_agent(command: &AgentCommand, cwd: &Path) -> Result<Child, AcpError> {
    spawn_agent_with(command, cwd, std::env::vars_os())
}

/// [`spawn_agent`] with the inherited environment passed in, so the filtering can be tested without changing the
/// test process's environment.
fn spawn_agent_with<I>(command: &AgentCommand, cwd: &Path, inherited: I) -> Result<Child, AcpError>
where
    I: IntoIterator<Item = (OsString, OsString)>,
{
    build_agent_command(command, cwd, inherited).spawn().map_err(AcpError::Spawn)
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

/// Copies events from the internal unbounded channel to the bounded consumer channel, in order.
async fn forward(mut from: mpsc::UnboundedReceiver<AcpEvent>, to: mpsc::Sender<AcpEvent>) {
    while let Some(event) = from.recv().await {
        if to.send(event).await.is_err() {
            break;
        }
    }
}
