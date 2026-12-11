//! Scripted turns of the mock agent. The prompt text selects the events; see the table in `mock.rs`.
//!
//! Every ordinary turn emits `UserMessage`, `Running`, the chunks, the keyword's extra events, `TurnEnded` and `Idle`.
//! `vanish`, `error`, `slow` and `/compact` replace that frame as described in `mock.rs`.

use std::time::Duration;

use dirigent_drivers::DriverError;
use dirigent_types::{
    AgentCommandInfo, Compaction, CompactionId, CompactionReason, CompactionStatus, ContextUsage, MessageId,
    NoticeLevel, PermissionOption, PermissionOptionKind, PermissionRequest, PermissionRequestId,
    PermissionResolution, PromptInput, SessionEventKind, SessionState, StopReason, TranscriptItem,
};
use tokio::sync::mpsc;

/// Pause between streamed chunks so tests can observe ordering.
const CHUNK_DELAY: Duration = Duration::from_millis(5);

/// How long a `long` prompt waits before it answers.
const LONG_DELAY: Duration = Duration::from_millis(300);

/// Commands the actor forwards to the running turn.
#[derive(Debug)]
pub(crate) enum TurnCommand {
    Cancel,
    /// A permission answer; the reply confirms it landed (`UnknownPermission` for a wrong id).
    Answer(PermissionRequestId, Option<String>, tokio::sync::oneshot::Sender<Result<(), DriverError>>),
}

/// One turn. Emits the contract's events in order and reports completion to the actor.
/// `done` carries `true` if the agent vanished (no terminal events), `false` otherwise.
pub(crate) async fn play_turn(
    input: PromptInput,
    events: mpsc::Sender<SessionEventKind>,
    mut commands: mpsc::Receiver<TurnCommand>,
    done: mpsc::Sender<bool>,
) {
    let text = input.text.clone();
    send(&events, SessionEventKind::ItemAdded(user_message(&input))).await;
    send(&events, SessionEventKind::StateChanged(SessionState::Running)).await;

    if text.contains("vanish") {
        // Simulate an agent that dies mid-turn: the event stream stops with no terminal events.
        let _ = done.send(true).await;
        return;
    }
    if text.contains("error") {
        // The real driver's path when a prompt fails: a notice and Idle, without `TurnEnded`.
        let notice =
            TranscriptItem::Notice { level: NoticeLevel::Error, text: "mock prompt failed".to_owned() };
        send(&events, SessionEventKind::ItemAdded(notice)).await;
        send(&events, SessionEventKind::StateChanged(SessionState::Idle)).await;
        let _ = done.send(false).await;
        return;
    }

    let stop = if text.contains("slow") {
        wait_for_cancel(&mut commands).await
    } else if text.contains("/compact") {
        compact(&events).await;
        StopReason::EndTurn
    } else {
        if text.contains("long") {
            tokio::time::sleep(LONG_DELAY).await;
        }
        if text.contains("echo") {
            let chunk = echo_text(&input);
            send_chunk(&events, chunk).await;
        } else {
            stream_chunks(&events).await;
        }
        extras(&text, &events).await;
        if text.contains("permission") {
            ask_permission(&events, &mut commands).await
        } else {
            StopReason::EndTurn
        }
    };
    send(&events, SessionEventKind::TurnEnded { stop_reason: stop }).await;
    send(&events, SessionEventKind::StateChanged(SessionState::Idle)).await;
    let _ = done.send(false).await;
}

/// Sends one event; a closed receiver means the session is gone, so nothing is left to tell.
async fn send(events: &mpsc::Sender<SessionEventKind>, kind: SessionEventKind) {
    let _ = events.send(kind).await;
}

/// The user message item for a prompt, with the metadata of its attachments.
fn user_message(input: &PromptInput) -> TranscriptItem {
    TranscriptItem::UserMessage {
        id: fresh_id(),
        text: input.text.clone(),
        attachments: input.attachments.iter().map(|a| a.meta.clone()).collect(),
    }
}

fn fresh_id() -> MessageId {
    MessageId::new(uuid::Uuid::now_v7().to_string())
}

/// Answer for `echo` prompts: `text=<..>;attachments=<name:mime:len,..>;context=<len|none>`.
fn echo_text(input: &PromptInput) -> String {
    let attachments = input
        .attachments
        .iter()
        .map(|a| format!("{}:{}:{}", a.meta.name, a.meta.mime, a.data.len()))
        .collect::<Vec<_>>()
        .join(",");
    let context = input.context.as_ref().map_or_else(|| "none".to_owned(), |c| c.len().to_string());
    format!("text={};attachments={attachments};context={context}", input.text)
}

/// Sends one agent chunk with a fresh message id.
async fn send_chunk(events: &mpsc::Sender<SessionEventKind>, text: String) {
    send(events, SessionEventKind::AgentMessageChunk { id: fresh_id(), text }).await;
}

/// Streams two agent chunks with a short pause between them.
async fn stream_chunks(events: &mpsc::Sender<SessionEventKind>) {
    let id = fresh_id();
    for chunk in ["Hello ", "world"] {
        send(events, SessionEventKind::AgentMessageChunk { id: id.clone(), text: chunk.to_owned() }).await;
        tokio::time::sleep(CHUNK_DELAY).await;
    }
}

/// The events a keyword adds on top of the ordinary frame: `commands`, `usage`, `usage0`, `title:<text>`.
async fn extras(text: &str, events: &mpsc::Sender<SessionEventKind>) {
    if text.contains("commands") {
        let names = ["compact", "review"];
        let commands = names
            .iter()
            .map(|name| AgentCommandInfo {
                name: (*name).to_owned(),
                description: String::new(),
                input_hint: None,
            })
            .collect();
        send(events, SessionEventKind::CommandsChanged(commands)).await;
    }
    if text.contains("bound") {
        let binding = dirigent_types::AgentBinding::new("bound-1");
        send(events, SessionEventKind::AgentBound(binding)).await;
    }
    if text.contains("usage0") {
        send(events, SessionEventKind::UsageUpdated(usage(0))).await;
    } else if text.contains("usage") {
        send(events, SessionEventKind::UsageUpdated(usage(4200))).await;
    }
    if let Some(index) = text.find("title:") {
        let title = text[index + "title:".len()..].trim();
        if !title.is_empty() {
            send(events, SessionEventKind::TitleChanged(title.to_owned())).await;
        }
    }
}

fn usage(used: u64) -> ContextUsage {
    ContextUsage { used, size: 10_000, cost: None, last_turn: None }
}

/// `/compact`: a compaction starts `InProgress`, the context shrinks to 800, then the same item completes.
async fn compact(events: &mpsc::Sender<SessionEventKind>) {
    let id = CompactionId::new(uuid::Uuid::now_v7().to_string());
    let mut compaction = Compaction {
        id,
        status: CompactionStatus::InProgress,
        reason: Some(CompactionReason::Manual),
        summary: None,
        tokens_before: None,
        error: None,
        will_retry: false,
    };
    send(events, SessionEventKind::ItemAdded(TranscriptItem::Compaction(compaction.clone()))).await;
    send(events, SessionEventKind::UsageUpdated(usage(800))).await;
    compaction.status = CompactionStatus::Completed;
    compaction.summary = Some("mock summary".to_owned());
    send(events, SessionEventKind::ItemAdded(TranscriptItem::Compaction(compaction))).await;
}

/// Emits the steering events for a running turn: the steered text as a user message and as a chunk.
pub(crate) async fn steer(events: &mpsc::Sender<SessionEventKind>, input: PromptInput) {
    send(events, SessionEventKind::ItemAdded(user_message(&input))).await;
    send_chunk(events, format!("steered: {}", input.text)).await;
}

/// Blocks until a cancel command arrives; permission answers are refused as unknown (none is pending).
async fn wait_for_cancel(commands: &mut mpsc::Receiver<TurnCommand>) -> StopReason {
    while let Some(cmd) = commands.recv().await {
        match cmd {
            TurnCommand::Cancel => return StopReason::Cancelled,
            TurnCommand::Answer(id, _, reply) => {
                let _ = reply.send(Err(DriverError::UnknownPermission(id.to_string())));
            }
        }
    }
    StopReason::Cancelled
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
    send(events, SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request))).await;
    send(events, SessionEventKind::StateChanged(SessionState::AwaitingPermission)).await;
    while let Some(cmd) = commands.recv().await {
        match cmd {
            TurnCommand::Answer(answered, option, reply) if answered == id => {
                let _ = reply.send(Ok(()));
                let resolution = match &option {
                    Some(option_id) => PermissionResolution::Selected { option_id: option_id.clone() },
                    None => PermissionResolution::Cancelled,
                };
                send(events, SessionEventKind::PermissionResolved { id: id.clone(), resolution }).await;
                send(events, SessionEventKind::StateChanged(SessionState::Running)).await;
                return StopReason::EndTurn;
            }
            TurnCommand::Cancel => {
                send(
                    events,
                    SessionEventKind::PermissionResolved {
                        id: id.clone(),
                        resolution: PermissionResolution::Cancelled,
                    },
                )
                .await;
                return StopReason::Cancelled;
            }
            TurnCommand::Answer(answered, _, reply) => {
                let _ = reply.send(Err(DriverError::UnknownPermission(answered.to_string())));
            }
        }
    }
    StopReason::Cancelled
}
