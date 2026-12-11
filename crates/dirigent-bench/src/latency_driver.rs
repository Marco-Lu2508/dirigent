//! Event latency and transcript load, measured in-process against the `dirigent-server` library.
//!
//! The bench driver emits chunks that carry their emit time; a WebSocket client on loopback stamps each one on
//! receipt. The transcript measurement stores a session of about 10 MiB of events and times the full response.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, MessageId, SessionEventKind, SessionState,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

/// Emits `AgentMessageChunk` events per turn as the prompt text asks for; see [`parse_prompt`].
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
                runtime: None,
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
            Ok(SessionHandle {
                capabilities: AgentCapabilities::default(),
                agent_session_id: None,
                commands: cmd_tx,
                events: evt_rx,
            })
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
                let (count, pace) = parse_prompt(&text);
                let id = MessageId::new(uuid::Uuid::now_v7().to_string());
                let mut ticker = pace.map(|period| {
                    let mut t = tokio::time::interval(period);
                    t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    t
                });
                for _ in 0..count {
                    if let Some(t) = ticker.as_mut() {
                        t.tick().await;
                    }
                    let stamp = epoch.elapsed().as_micros();
                    let chunk =
                        SessionEventKind::AgentMessageChunk { id: id.clone(), text: format!("{stamp}") };
                    if events.send(chunk).await.is_err() {
                        return;
                    }
                }
                let stop = dirigent_types::StopReason::EndTurn;
                let _ = events.send(SessionEventKind::TurnEnded { stop_reason: stop }).await;
                let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
            }
            SessionCommand::Cancel { .. } | SessionCommand::AnswerPermission { .. } => {}
            SessionCommand::Close => {
                let _ = events.send(SessionEventKind::Closed).await;
                break;
            }
            // The bench measures prompts only.
            other => {
                let what = other.name();
                other.refuse(DriverError::Unsupported(what.to_owned()));
            }
        }
    }
}

/// Parses a prompt of the form `"<count>"` (burst: every chunk at once) or `"<count>@<period_ms>"` (paced: one chunk
/// every `period_ms` milliseconds, first chunk after one period). An unparsable prompt means one burst chunk.
#[must_use]
pub fn parse_prompt(text: &str) -> (usize, Option<Duration>) {
    let text = text.trim();
    match text.split_once('@') {
        Some((count, period)) => {
            let count = count.trim().parse().unwrap_or(1);
            let period_ms: u64 = period.trim().parse().unwrap_or(0);
            (count, (period_ms > 0).then(|| Duration::from_millis(period_ms)))
        }
        None => (text.parse().unwrap_or(1), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_prompt_is_a_plain_count() {
        assert_eq!(parse_prompt("2000"), (2000, None));
        assert_eq!(parse_prompt(" 7 "), (7, None));
    }

    #[test]
    fn paced_prompt_carries_a_period() {
        assert_eq!(parse_prompt("1000@5"), (1000, Some(Duration::from_millis(5))));
    }

    #[test]
    fn unparsable_prompt_is_one_burst_chunk() {
        assert_eq!(parse_prompt("hello"), (1, None));
        assert_eq!(parse_prompt("10@x"), (10, None));
    }
}
