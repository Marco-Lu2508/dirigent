//! A scripted `AgentDriver` that follows the event contract of `dirigent-drivers`. Tests use it instead of real agents.
//!
//! Prompt behaviour: a turn emits `UserMessage`, `Running`, two `AgentMessageChunk`s, `TurnEnded` and `Idle`.
//! A prompt containing "permission" emits a permission request and waits for the answer before it finishes.
//! A prompt containing "slow" waits until cancelled and then ends with `Cancelled`.
//! While a turn runs, another prompt is refused with `Busy`.

use std::sync::Arc;
use std::time::Duration;

use dirigent_drivers::{AgentDriver, DriverError, SessionCommand, SessionHandle, StartSession};
use dirigent_types::{
    AgentCapabilities, AgentId, AgentInfo, AgentProtocol, MessageId, PermissionOption, PermissionOptionKind,
    PermissionRequest, PermissionRequestId, PermissionResolution, SessionEventKind, SessionState, StopReason,
    TranscriptItem,
};
use futures::future::BoxFuture;
use tokio::sync::mpsc;

/// Pause between streamed chunks so tests can observe ordering.
const CHUNK_DELAY: Duration = Duration::from_millis(5);

/// Scripted agent driver.
#[derive(Debug, Clone)]
pub struct MockDriver {
    info: AgentInfo,
}

impl MockDriver {
    /// A mock agent with the given id and availability.
    #[must_use]
    pub fn new(id: &str, available: bool) -> Self {
        Self {
            info: AgentInfo {
                id: AgentId::new(id),
                name: format!("Mock {id}"),
                protocol: AgentProtocol::Acp,
                available,
                description: None,
                runtime: None,
            },
        }
    }

    /// The driver as the trait object the server takes.
    #[must_use]
    pub fn arc(self) -> Arc<dyn AgentDriver> {
        Arc::new(self)
    }
}

impl AgentDriver for MockDriver {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn start_session(&self, _params: StartSession) -> BoxFuture<'_, Result<SessionHandle, DriverError>> {
        Box::pin(async move {
            let (cmd_tx, cmd_rx) = mpsc::channel(32);
            let (evt_tx, evt_rx) = mpsc::channel(256);
            tokio::spawn(run_actor(cmd_rx, evt_tx));
            Ok(SessionHandle {
                capabilities: AgentCapabilities { cancel: true, ..AgentCapabilities::default() },
                agent_session_id: None,
                commands: cmd_tx,
                events: evt_rx,
            })
        })
    }
}

/// Commands the actor forwards to the running turn.
enum TurnCommand {
    Cancel,
    Answer(PermissionRequestId, Option<String>),
}

/// The session actor: one per session. It starts in `Starting`, moves to `Idle`, and runs at most one turn.
async fn run_actor(mut cmds: mpsc::Receiver<SessionCommand>, events: mpsc::Sender<SessionEventKind>) {
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Starting)).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    let (done_tx, mut done_rx) = mpsc::channel::<bool>(1);
    let mut turn: Option<mpsc::Sender<TurnCommand>> = None;

    loop {
        tokio::select! {
            cmd = cmds.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    SessionCommand::Prompt { text, accepted } => {
                        if turn.is_some() {
                            let _ = accepted.send(Err(DriverError::Busy));
                            continue;
                        }
                        let _ = accepted.send(Ok(()));
                        let (tx, rx) = mpsc::channel(8);
                        turn = Some(tx);
                        tokio::spawn(play_turn(text, events.clone(), rx, done_tx.clone()));
                    }
                    SessionCommand::Cancel => {
                        if let Some(tx) = &turn {
                            let _ = tx.send(TurnCommand::Cancel).await;
                        }
                    }
                    SessionCommand::AnswerPermission { request_id, option_id } => {
                        if let Some(tx) = &turn {
                            let _ = tx.send(TurnCommand::Answer(request_id, option_id)).await;
                        }
                    }
                    SessionCommand::Close => {
                        let _ = events.send(SessionEventKind::StateChanged(SessionState::Closed)).await;
                        let _ = events.send(SessionEventKind::Closed).await;
                        break;
                    }
                    // The mock implements only the P0 commands.
                    other => {
                        let what = other.name();
                        other.refuse(DriverError::Unsupported(what.to_owned()));
                    }
                }
            }
            Some(vanished) = done_rx.recv() => {
                if vanished {
                    // The agent died: drop the event sender so the server sees the stream end.
                    break;
                }
                turn = None;
            }
        }
    }
}

/// One turn. Emits the contract's events in order and reports completion to the actor.
async fn play_turn(
    text: String,
    events: mpsc::Sender<SessionEventKind>,
    mut commands: mpsc::Receiver<TurnCommand>,
    done: mpsc::Sender<bool>,
) {
    let _ = events
        .send(SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new(uuid::Uuid::now_v7().to_string()),
            text: text.clone(),
            attachments: Vec::new(),
        }))
        .await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Running)).await;
    if text.contains("vanish") {
        // Simulate an agent that dies mid-turn: the event stream stops with no terminal events.
        let _ = done.send(true).await;
        return;
    }

    let stop = if text.contains("slow") {
        wait_for_cancel(&mut commands).await;
        StopReason::Cancelled
    } else {
        stream_chunks(&events).await;
        if text.contains("permission") {
            ask_permission(&events, &mut commands).await
        } else {
            StopReason::EndTurn
        }
    };
    let _ = events.send(SessionEventKind::TurnEnded { stop_reason: stop }).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::Idle)).await;
    let _ = done.send(false).await;
}

/// Streams two agent chunks with a short pause between them.
async fn stream_chunks(events: &mpsc::Sender<SessionEventKind>) {
    let id = MessageId::new(uuid::Uuid::now_v7().to_string());
    for chunk in ["Hello ", "world"] {
        let _ =
            events.send(SessionEventKind::AgentMessageChunk { id: id.clone(), text: chunk.to_owned() }).await;
        tokio::time::sleep(CHUNK_DELAY).await;
    }
}

/// Blocks until a cancel command arrives; ignores everything else.
async fn wait_for_cancel(commands: &mut mpsc::Receiver<TurnCommand>) {
    while let Some(cmd) = commands.recv().await {
        if matches!(cmd, TurnCommand::Cancel) {
            return;
        }
    }
}

/// Emits a permission request and waits for its answer. A cancel resolves it as cancelled.
async fn ask_permission(
    events: &mpsc::Sender<SessionEventKind>,
    commands: &mut mpsc::Receiver<TurnCommand>,
) -> StopReason {
    let id = PermissionRequestId::new(uuid::Uuid::now_v7().to_string());
    let request = PermissionRequest {
        id: id.clone(),
        tool_call_id: None,
        title: "Run mock command".to_owned(),
        options: vec![
            PermissionOption {
                id: "allow".to_owned(),
                name: "Allow".to_owned(),
                kind: PermissionOptionKind::AllowOnce,
            },
            PermissionOption {
                id: "reject".to_owned(),
                name: "Reject".to_owned(),
                kind: PermissionOptionKind::RejectOnce,
            },
        ],
        resolution: None,
    };
    let _ = events.send(SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request))).await;
    let _ = events.send(SessionEventKind::StateChanged(SessionState::AwaitingPermission)).await;
    while let Some(cmd) = commands.recv().await {
        match cmd {
            TurnCommand::Answer(answered, option) if answered == id => {
                let resolution = match &option {
                    Some(option_id) => PermissionResolution::Selected { option_id: option_id.clone() },
                    None => PermissionResolution::Cancelled,
                };
                let _ =
                    events.send(SessionEventKind::PermissionResolved { id: id.clone(), resolution }).await;
                let _ = events.send(SessionEventKind::StateChanged(SessionState::Running)).await;
                return StopReason::EndTurn;
            }
            TurnCommand::Cancel => {
                let _ = events
                    .send(SessionEventKind::PermissionResolved {
                        id: id.clone(),
                        resolution: PermissionResolution::Cancelled,
                    })
                    .await;
                return StopReason::Cancelled;
            }
            TurnCommand::Answer(..) => {}
        }
    }
    StopReason::Cancelled
}
