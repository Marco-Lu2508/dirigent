//! Probing an agent without a session: spawn it, run the handshake, report what it announced, kill it.
//!
//! [`Link`] is the one-connection engine behind [`AcpProbe`] and [`crate::AcpAuth`]: the same spawn, the same client
//! capabilities and the same stderr tail as a session, but no session events, no permission and no fs handlers.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{InitializeRequest, NewSessionRequest};
use agent_client_protocol::{Agent, ByteStreams, Client};
use dirigent_types::{AuthMethodView, SessionControls};
use tokio::process::Child;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout};
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use crate::auth::{Op, serve_ops};
use crate::config::AgentCommand;
use crate::connection::client_capabilities;
use crate::error::AcpError;
use crate::mapping;
use crate::session::spawn_agent;
use crate::stderr::{self, StderrTail};

/// ACP error code for "authentication required".
const AUTH_REQUIRED_CODE: i32 = -32000;
/// How long a finished agent may take to report its exit or close stderr.
const EXIT_WAIT: Duration = Duration::from_secs(1);

/// How a probe runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeOptions {
    /// Bound for the whole call: spawn, handshake and cleanup of the process.
    pub timeout: Duration,
    /// Also send `session/new`, to learn whether the agent needs a sign-in.
    pub new_session: bool,
}

/// What the agent announced.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeReport {
    /// `agentInfo.name`, when announced.
    pub agent_name: Option<String>,
    /// `agentInfo.version`, when announced.
    pub agent_version: Option<String>,
    /// The authentication methods of `initialize`; `terminal` marks the ones that run in a terminal.
    pub auth_methods: Vec<AuthMethodView>,
    /// The agent advertises `agentCapabilities.auth.logout`.
    pub can_logout: bool,
    /// The session controls; always `None` until the controls snapshot exists in this crate.
    pub controls: Option<SessionControls>,
    /// `session/new` was refused with the authentication-required code (only with `new_session`).
    pub auth_required: bool,
    /// The last lines the agent wrote to stderr.
    pub stderr_tail: String,
}

/// Starts an agent only to ask what it can do.
#[derive(Debug, Clone, Copy)]
pub struct AcpProbe;

impl AcpProbe {
    /// Spawns `command` in `cwd`, sends `initialize` (and `session/new` with `opts.new_session`), then kills the
    /// agent. An authentication-required answer to `session/new` is a result (`auth_required`), not an error.
    ///
    /// # Errors
    /// [`AcpError::Spawn`] if the process cannot start, and [`AcpError::Initialize`] if the handshake fails or does
    /// not finish within `opts.timeout`; the message carries the exit status and the stderr tail. The process is
    /// gone when this returns, in every case.
    pub async fn run(
        command: AgentCommand,
        cwd: PathBuf,
        opts: ProbeOptions,
    ) -> Result<ProbeReport, AcpError> {
        let deadline = Instant::now() + opts.timeout;
        let opened = Link::open(&command, &cwd, opts.new_session, false, deadline, true).await;
        let (mut link, mut report) = opened?;
        link.finish().await;
        report.stderr_tail = link.tail.snapshot();
        Ok(report)
    }
}

/// One agent process with one ACP connection.
pub(crate) struct Link {
    child: Child,
    /// The process group the agent leads, when it was started in one. `finish` kills the whole group.
    group: Option<u32>,
    pub(crate) tail: Arc<StderrTail>,
    capture: Option<JoinHandle<()>>,
    task: JoinHandle<()>,
    pub(crate) ops: mpsc::UnboundedSender<Op>,
}

impl Link {
    /// Spawns the agent and runs the handshake before `deadline`. With `serve`, the connection stays open and
    /// answers [`Op`]s afterwards. With `group`, the agent leads its own process group, which `finish` kills with
    /// it. On failure the process is gone.
    pub(crate) async fn open(
        command: &AgentCommand,
        cwd: &std::path::Path,
        new_session: bool,
        serve: bool,
        deadline: Instant,
        group: bool,
    ) -> Result<(Link, ProbeReport), AcpError> {
        let cwd = tokio::fs::canonicalize(cwd).await.map_err(AcpError::Spawn)?;
        let mut child = spawn_agent(command, &cwd, group).await?;
        let group = if group { child.id() } else { None };
        let (Some(stdin), Some(stdout), Some(stderr_pipe)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill().await;
            return Err(AcpError::Initialize("the agent process has no stdio pipes".to_owned()));
        };
        let tail = Arc::new(StderrTail::default());
        let capture = Some(tokio::spawn(stderr::capture(stderr_pipe, tail.clone())));
        let (report_tx, report_rx) = oneshot::channel();
        let (ops, ops_rx) = mpsc::unbounded_channel();
        let transport = ByteStreams::new(stdin.compat_write(), stdout.compat());
        let task = tokio::spawn(async move {
            let _ = Client
                .v1()
                .connect_with(transport, async move |cx: ConnectionTo<Agent>| {
                    let outcome = gather(&cx, &cwd, new_session).await;
                    let failed = outcome.is_err();
                    let _ = report_tx.send(outcome);
                    if serve && !failed {
                        serve_ops(&cx, ops_rx).await;
                    }
                    Ok(())
                })
                .await;
        });
        let mut link = Link { child, group, tail, capture, task, ops };
        let remaining = deadline.saturating_duration_since(Instant::now());
        let cause = match timeout(remaining, report_rx).await {
            Ok(Ok(Ok(mut report))) => {
                report.stderr_tail = link.tail.snapshot();
                return Ok((link, report));
            }
            Ok(Ok(Err(error))) => error,
            Ok(Err(_)) => "agent connection ended during the handshake".to_owned(),
            Err(_) => format!("no handshake answer within {remaining:?}"),
        };
        link.finish().await;
        Err(AcpError::Initialize(link.tail.annotate(cause)))
    }

    /// Ends the connection and the process and waits until it is gone and stderr is read.
    pub(crate) async fn finish(&mut self) {
        self.task.abort();
        kill_group(self.group);
        let _ = self.child.kill().await;
        if let Some(capture) = self.capture.take() {
            let _ = timeout(EXIT_WAIT, capture).await;
        }
    }
}

/// Sends SIGKILL to a process group the agent led: the agent and every process it started that stayed in it.
/// A process that called `setsid` leaves the group and is not reached here; the CLI reports those instead.
fn kill_group(group: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = group.and_then(|id| i32::try_from(id).ok()).and_then(rustix::process::Pid::from_raw) {
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
    #[cfg(not(unix))]
    let _ = group;
}

/// Sends `initialize` and, when asked, `session/new`, and maps the answers.
async fn gather(
    cx: &ConnectionTo<Agent>,
    cwd: &std::path::Path,
    new_session: bool,
) -> Result<ProbeReport, String> {
    let init = cx
        .send_request(
            InitializeRequest::new(ProtocolVersion::V1).client_capabilities(client_capabilities(true)),
        )
        .block_task()
        .await
        .map_err(|error| error.to_string())?;
    let auth_methods = mapping::auth_methods(&init.auth_methods);
    let mut auth_required = false;
    if new_session {
        let created = cx.send_request(NewSessionRequest::new(cwd.to_path_buf())).block_task().await;
        if let Err(error) = created {
            if i32::from(error.code) == AUTH_REQUIRED_CODE {
                auth_required = true;
            } else {
                return Err(error.to_string());
            }
        }
    }
    Ok(ProbeReport {
        agent_name: init.agent_info.as_ref().map(|info| info.name.clone()),
        agent_version: init.agent_info.as_ref().map(|info| info.version.clone()),
        auth_methods,
        can_logout: init.agent_capabilities.auth.logout.is_some(),
        controls: None,
        auth_required,
        stderr_tail: String::new(),
    })
}
