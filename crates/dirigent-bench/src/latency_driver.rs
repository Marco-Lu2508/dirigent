//! Event latency and transcript load, measured in-process against the `dirigent-server` library.
//!
//! The bench driver emits chunks that carry their emit time; a WebSocket client on loopback stamps each one on
//! receipt. The transcript measurement stores a session of about 10 MiB of events and times the full response.

use std::sync::Arc;
use std::time::Instant;

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, MessageId, SessionEventKind, SessionState,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

/// Emits as many `AgentMessageChunk` events per turn as the prompt text asks for (a number, 1 when unparsable).
/// Each chunk's text is the emit time in microseconds since `epoch`, so the receiver can compute the latency from
/// the payload alone.
pub struct LatencyDriver {
    info: AgentInfo,
    /// Instant all emit times are measured from.
    pub epoch: Instant,
}

impl LatencyDriver {
    /// A driver for agent `bench`, timed from `epoch`.
    #[must_use]
    pub fn new(epoch: Instant) -> Self {
        Self {
            info: AgentInfo {
                id: AgentId::new("bench"),
                name: "Bench".to_owned(),
                protocol: AgentProtocol::Acp,
                available: true,
                description: None,
            },
            epoch,
        }
    }

    /// The driver as the trait object the server takes.
    #[must_use]
    pub fn arc(self) -> Arc<dyn AgentDriver> {
        Arc::new(self)
    }
}

impl AgentDriver for LatencyDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        let epoch = self.epoch;
        Box::pin(async move {
            let (cmd_tx, cmd_rx) = mpsc::channel(32);
            let (evt_tx, evt_rx) = mpsc::channel(4096);
            tokio::spawn(run_latency_session(epoch, cmd_rx, evt_tx));
            Ok(SessionHandle { capabilities: AgentCapabilities::default(), commands: cmd_tx, events: evt_rx })
        })
    }
}

/// Session actor: `Starting`, then `Idle`; on each prompt it streams the requested number of timed chunks and ends
/// the turn.
async fn run_latency_session(
    epoch: Instant,
    mut cmds: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
) {
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            SessionCommand::Prompt { text, accepted } => {
                let _ = accepted.send(Ok(()));
                let count: usize = text.trim().parse().unwrap_or(1);
                let id = MessageId::new(uuid::Uuid::now_v7().to_string());
                for _ in 0..count {
                    let stamp = epoch.elapsed().as_micros();
                    let text = format!("{stamp}");
                    if events
                        .send(SessionEventKind::AgentMessageChunk { id: id.clone(), text })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
                let stop = dirigent_types::StopReason::EndTurn;
                let _ = events.send(SessionEventKind::TurnEnded { stop_reason: stop }).await;
                let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
            }
            SessionCommand::Cancel | SessionCommand::AnswerPermission { .. } => {}
            SessionCommand::Close => {
                let _ = events.send(SessionEventKind::Closed).await;
                break;
            }
        }
    }
}
