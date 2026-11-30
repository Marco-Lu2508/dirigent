//! Owns the agent's lifecycle, a child process or an attached stream. It reports how the agent ended, kills it on
//! request, and closes the session with a reason that includes the last stderr lines.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::error::AcpError;
use crate::shared::Shared;
use crate::stderr::StderrTail;
use crate::transport::AgentLifecycle;

/// How long a connection that ended on its own waits for the agent to report its exit before the agent is killed.
const EXIT_GRACE: Duration = Duration::from_secs(1);
/// How long the stderr reader may run after the agent ended. A grandchild may keep the pipe open.
const STDERR_DRAIN: Duration = Duration::from_secs(1);
/// How long a failed handshake waits for the supervisor's report before it falls back to the connection error.
const HANDSHAKE_EXIT_WAIT: Duration = Duration::from_secs(2);

/// Channels that connect the supervisor with the session handle and the connection task.
pub(crate) struct Wiring {
    /// Answered by `shutdown`: the agent is killed and the sender is acknowledged once it is gone. Dropping the
    /// sender (the last session handle is gone) also kills the agent.
    pub shutdown: oneshot::Receiver<oneshot::Sender<()>>,
    /// Receives the reason when the ACP connection ends.
    pub connection_ended: oneshot::Receiver<String>,
    /// Receives the cause when the output of an attached stream ends; `None` for a child process, which reports its
    /// own exit.
    pub reader_ended: Option<oneshot::Receiver<String>>,
    /// Receives the final close reason, so that `start` can report it when the handshake fails.
    pub finished: oneshot::Sender<String>,
}

/// Waits for the agent to end, kills it on request, and closes the session with the final reason.
///
/// `capture` is the stderr reader; there is none for an agent without a diagnostic stream.
pub(crate) async fn supervise(
    mut lifecycle: Box<dyn AgentLifecycle>,
    shared: Arc<Shared>,
    stderr: Arc<StderrTail>,
    capture: Option<JoinHandle<()>>,
    wiring: Wiring,
) {
    let Wiring { shutdown, connection_ended, reader_ended, finished } = wiring;
    let (reason, ack) = tokio::select! {
        reason = lifecycle.exited() => (reason, None),
        request = shutdown => {
            lifecycle.kill().await;
            ("shut down by the client".to_owned(), request.ok())
        }
        cause = ended(connection_ended, reader_ended) => {
            // The connection or the agent's output can end a moment before the agent reports its exit; give the
            // exit a chance to win.
            if let Ok(reason) = timeout(EXIT_GRACE, lifecycle.exited()).await {
                (reason, None)
            } else {
                lifecycle.kill().await;
                (format!("agent connection failed: {cause}"), None)
            }
        }
    };
    if let Some(capture) = capture {
        let _ = timeout(STDERR_DRAIN, capture).await;
    }
    let reason = stderr.annotate(reason);
    shared.close(reason.clone());
    if let Some(ack) = ack {
        let _ = ack.send(());
    }
    let _ = finished.send(reason);
}

/// Resolves with the cause once the ACP connection has ended or, for an attached stream, its output has.
async fn ended(connection: oneshot::Receiver<String>, reader: Option<oneshot::Receiver<String>>) -> String {
    let connection = async { connection.await.unwrap_or_else(|_| "agent connection closed".to_owned()) };
    let Some(reader) = reader else {
        return connection.await;
    };
    let reader = async {
        match reader.await {
            Ok(cause) => cause,
            // The reader was dropped without reaching its end: the connection ended, which the other arm reports.
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        cause = connection => cause,
        cause = reader => cause,
    }
}

/// The error for a handshake that failed. Prefers the supervisor's report, which holds the exit status and stderr.
pub(crate) async fn handshake_failure(
    cause: String,
    finished: oneshot::Receiver<String>,
    stderr: &StderrTail,
) -> AcpError {
    match timeout(HANDSHAKE_EXIT_WAIT, finished).await {
        Ok(Ok(reason)) => AcpError::Initialize(reason),
        _ => AcpError::Initialize(stderr.annotate(cause)),
    }
}
