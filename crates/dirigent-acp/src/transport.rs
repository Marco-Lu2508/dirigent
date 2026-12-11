//! What carries an ACP conversation: the agent's byte streams and a handle on its life.
//!
//! A session needs four things from wherever the agent runs: the bytes the agent writes (its stdout), a way to write
//! to it (its stdin), optionally its diagnostic output (stderr), and an [`AgentLifecycle`] that reports how the agent
//! ends and can end it. A child process provides all four through its pipes. An [`AttachedStream`] lets the caller
//! provide them for an agent that is not a child of this process, for example a command running in a container that
//! is reached through the container engine's exec stream. Both reach the session as the same type, so the session
//! and its supervisor do not know which one they run on.

use std::io;
use std::pin::Pin;
use std::process::ExitStatus;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::future::BoxFuture;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::process::Child;
use tokio::sync::oneshot;
use tokio::time::timeout;

use crate::error::AcpError;

/// The read half of an attachment. Pinned so that streams that are not `Unpin` can be attached.
pub(crate) type BoxRead = Pin<Box<dyn AsyncRead + Send>>;
/// The write half of an attachment, see [`BoxRead`].
pub(crate) type BoxWrite = Pin<Box<dyn AsyncWrite + Send>>;

/// The handle on an agent that a session did not spawn itself: how the agent ends, and how to end it.
///
/// A session calls these methods from one task, one at a time. It calls [`kill`](Self::kill) when the session is
/// stopped with [`AcpSession::shutdown`](crate::AcpSession::shutdown), when the last session handle is dropped, when
/// the connection or the agent's output ended but the agent reported no exit within a second, and when the session
/// cannot start (invalid working directory, failed handshake) while the agent still runs. After a failed start
/// nothing is left running.
pub trait AgentLifecycle: Send + 'static {
    /// Resolves with a description for people (for example "exec exited with status 3") once the agent has ended,
    /// by itself or because it was killed. The description becomes the `reason` of
    /// [`AcpEvent::Exited`](crate::AcpEvent::Exited).
    ///
    /// Must be cancel safe: the session may drop the returned future before it resolves and call this method again.
    /// Resolving after the agent's output has ended avoids losing the last output of the agent.
    fn exited(&mut self) -> BoxFuture<'_, String>;

    /// Ends the agent and resolves once it is gone. Must return promptly when the agent has ended already, and must
    /// not wait forever: [`AcpSession::shutdown`](crate::AcpSession::shutdown) waits for it.
    fn kill(&mut self) -> BoxFuture<'_, ()>;

    /// Operating-system id of the agent when it is a process of this machine, for diagnostics and tests; `None`
    /// (the default) for an agent that is reached over a stream.
    fn process_id(&self) -> Option<u32> {
        None
    }
}

/// An agent reached through a pair of byte streams instead of a child process.
///
/// `reader` yields what the agent writes (newline-delimited JSON-RPC, its stdout) and `writer` feeds the agent (its
/// stdin); the streams must be raw, because a terminal in between would corrupt the line framing. The session
/// closes `writer` when the connection ends. The optional stderr stream is drained for the whole session: the last
/// lines are logged at debug level and appended to the reason of a failed start or an exit.
///
/// When `reader` reaches its end or fails, the session treats the agent as gone: it gives the lifecycle a second to
/// report the exit, kills the agent if none comes, and closes. A lifecycle that cannot observe the exit therefore
/// still ends the session when the stream ends.
///
/// Pass it to [`AcpSession::start_stream`](crate::AcpSession::start_stream).
pub struct AttachedStream {
    /// What the agent writes.
    pub(crate) reader: BoxRead,
    /// What the agent reads.
    pub(crate) writer: BoxWrite,
    /// The agent's diagnostic output, when the stream carries it.
    pub(crate) stderr: Option<BoxRead>,
    /// Reports and causes the end of the agent.
    pub(crate) lifecycle: Box<dyn AgentLifecycle>,
    /// Whether the end of `reader` closes the session. A child process reports its own exit instead.
    eof_ends_session: bool,
}

impl AttachedStream {
    /// Joins the two halves of the connection with the lifecycle of the agent behind them.
    #[must_use]
    pub fn new<R, W, L>(reader: R, writer: W, lifecycle: L) -> Self
    where
        R: AsyncRead + Send + 'static,
        W: AsyncWrite + Send + 'static,
        L: AgentLifecycle,
    {
        Self {
            reader: Box::pin(reader),
            writer: Box::pin(writer),
            stderr: None,
            lifecycle: Box::new(lifecycle),
            eof_ends_session: true,
        }
    }

    /// Adds the agent's diagnostic output (its stderr).
    #[must_use]
    pub fn with_stderr<E>(mut self, stderr: E) -> Self
    where
        E: AsyncRead + Send + 'static,
    {
        self.stderr = Some(Box::pin(stderr));
        self
    }

    /// Takes the pipes of a freshly spawned child (all three stdio streams piped) and makes the process the
    /// lifecycle: it is reported by its exit status and killed by `kill` or when dropped. The end of its output does
    /// not close the session by itself; the exit status does.
    pub(crate) fn from_child(mut child: Child) -> Result<Self, AcpError> {
        let stdin = child.stdin.take().ok_or_else(|| missing_pipe("stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| missing_pipe("stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| missing_pipe("stderr"))?;
        let mut stream = Self::new(stdout, stdin, ProcessLifecycle { child }).with_stderr(stderr);
        stream.eof_ends_session = false;
        Ok(stream)
    }

    /// For a stream whose end closes the session: wraps the reader and returns the receiver that resolves, with the
    /// cause, once the reader ends or fails. `None` for a child process.
    pub(crate) fn watch_eof(&mut self) -> Option<oneshot::Receiver<String>> {
        if !self.eof_ends_session {
            return None;
        }
        let (ended, receiver) = oneshot::channel();
        let inner = std::mem::replace(&mut self.reader, Box::pin(tokio::io::empty()));
        self.reader = Box::pin(EofWatch { inner, ended: Some(ended) });
        Some(receiver)
    }
}

/// A reader that reports once, to the supervisor, that it reached its end or failed.
struct EofWatch {
    inner: BoxRead,
    ended: Option<oneshot::Sender<String>>,
}

impl AsyncRead for EofWatch {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let asked = buf.remaining() > 0;
        let before = buf.filled().len();
        let poll = this.inner.as_mut().poll_read(cx, buf);
        let cause = match &poll {
            Poll::Ready(Ok(())) if asked && buf.filled().len() == before => {
                Some("agent output ended".to_owned())
            }
            Poll::Ready(Err(error)) => Some(format!("reading agent output failed: {error}")),
            _ => None,
        };
        if let Some(cause) = cause
            && let Some(ended) = this.ended.take()
        {
            // The supervisor may be gone already (the session was stopped); nothing depends on the report then.
            let _ = ended.send(cause);
        }
        poll
    }
}

fn missing_pipe(name: &str) -> AcpError {
    AcpError::Spawn(io::Error::other(format!("no {name} pipe")))
}

/// A child process as a lifecycle. The command is spawned with `kill_on_drop`, so dropping this kills the process.
///
/// Killing is process-group based on Unix: the agent is spawned as its own group leader, `kill` sends `TERM`
/// to the whole group, waits briefly for the leader, then sends `KILL` to the group (a leader that exits on
/// `TERM` can still leave members that ignored it). Descendants that left the group themselves (their own
/// `setsid`) are outside this reach, as with every group kill. On Windows there are no POSIX process groups:
/// only the direct child is terminated (`start_kill`), and grandchildren the agent started may survive —
/// documented behaviour of this platform, not a silent promise of more.
struct ProcessLifecycle {
    child: Child,
}

/// How long the group leader may take to exit after `TERM` before the group gets `KILL`.
#[cfg(unix)]
const GROUP_TERM_GRACE: Duration = Duration::from_secs(1);

/// Signals a whole process group by its leader's pid. Errors (no such group any more) are ignored here:
/// the caller reaps the leader separately and logs nothing further.
#[cfg(unix)]
fn signal_group(pid: u32, signal: rustix::process::Signal) {
    if let Ok(raw) = i32::try_from(pid)
        && let Some(group) = rustix::process::Pid::from_raw(raw)
    {
        let _ = rustix::process::kill_process_group(group, signal);
    }
}

impl AgentLifecycle for ProcessLifecycle {
    fn exited(&mut self) -> BoxFuture<'_, String> {
        Box::pin(async move { exit_reason(self.child.wait().await) })
    }

    fn kill(&mut self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            #[cfg(unix)]
            {
                // TERM the group first so the agent (and what it started) can shut down in order, then
                // KILL the group: members that ignored TERM — or outlived a leader that honoured it —
                // still die. The pid is taken up front: once the leader is reaped its id may be gone,
                // but the group can outlive it. A group that is already gone signals nobody.
                let pid = self.child.id();
                if let Some(pid) = pid {
                    signal_group(pid, rustix::process::Signal::TERM);
                }
                let reaped = timeout(GROUP_TERM_GRACE, self.child.wait()).await;
                if let Some(pid) = pid {
                    signal_group(pid, rustix::process::Signal::KILL);
                }
                if reaped.is_err() {
                    let _ = self.child.wait().await;
                }
            }
            #[cfg(not(unix))]
            {
                if let Err(error) = self.child.start_kill() {
                    tracing::debug!(%error, "could not kill the agent process; it may have exited");
                }
                let _ = self.child.wait().await;
            }
        })
    }

    fn process_id(&self) -> Option<u32> {
        self.child.id()
    }
}

fn exit_reason(status: io::Result<ExitStatus>) -> String {
    match status {
        Ok(status) => format!("agent process exited with {status}"),
        Err(error) => format!("waiting for the agent process failed: {error}"),
    }
}
