//! Owns the agent process. It reports how the process ended, kills it on request, and closes the session with a
//! reason that includes the last stderr lines.

use std::io;
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::Duration;

use tokio::process::Child;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::error::AcpError;
use crate::shared::Shared;
use crate::stderr::StderrTail;

/// How long a connection that ended on its own waits for the process to exit before the process is killed.
const EXIT_GRACE: Duration = Duration::from_secs(1);
/// How long the stderr reader may run after the process exited. A grandchild may keep the pipe open.
const STDERR_DRAIN: Duration = Duration::from_secs(1);
/// How long a failed handshake waits for the supervisor's report before it falls back to the connection error.
const HANDSHAKE_EXIT_WAIT: Duration = Duration::from_secs(2);

/// Channels that connect the supervisor with the session handle and the connection task.
pub(crate) struct Wiring {
    /// Answered by `shutdown`: the process is killed and the sender is acknowledged once it is reaped. Dropping the
    /// sender (the last session handle is gone) also kills the process.
    pub shutdown: oneshot::Receiver<oneshot::Sender<()>>,
    /// Receives the reason when the ACP connection ends.
    pub connection_ended: oneshot::Receiver<String>,
    /// Receives the final close reason, so that `start` can report it when the handshake fails.
    pub finished: oneshot::Sender<String>,
}

/// Waits for the process to end, kills it on request, and closes the session with the final reason.
pub(crate) async fn supervise(
    mut child: Child,
    shared: Arc<Shared>,
    stderr: Arc<StderrTail>,
    capture: JoinHandle<()>,
    wiring: Wiring,
) {
    let Wiring { shutdown, connection_ended, finished } = wiring;
    let (reason, ack) = tokio::select! {
        status = child.wait() => (exit_reason(status), None),
        request = shutdown => {
            kill(&mut child).await;
            ("shut down by the client".to_owned(), request.ok())
        }
        ended = connection_ended => {
            // The connection can end a moment before the process exits; give the exit status a chance to win.
            let cause = ended.unwrap_or_else(|_| "agent connection closed".to_owned());
            if let Ok(status) = timeout(EXIT_GRACE, child.wait()).await {
                (exit_reason(status), None)
            } else {
                kill(&mut child).await;
                (format!("agent connection failed: {cause}"), None)
            }
        }
    };
    let _ = timeout(STDERR_DRAIN, capture).await;
    let reason = stderr.annotate(reason);
    shared.close(reason.clone());
    if let Some(ack) = ack {
        let _ = ack.send(());
    }
    let _ = finished.send(reason);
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

fn exit_reason(status: io::Result<ExitStatus>) -> String {
    match status {
        Ok(status) => format!("agent process exited with {status}"),
        Err(error) => format!("waiting for the agent process failed: {error}"),
    }
}

async fn kill(child: &mut Child) {
    if let Err(error) = child.start_kill() {
        tracing::debug!(%error, "could not kill the agent process; it may have exited");
    }
    let _ = child.wait().await;
}
