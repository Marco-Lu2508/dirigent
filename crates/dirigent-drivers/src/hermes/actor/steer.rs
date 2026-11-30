//! Steering: `/steer <text>` as a side prompt next to the running turn.

use dirigent_types::transcript::TranscriptItem;
use dirigent_types::{MessageId, PromptInput, SessionEventKind, SessionState, SteerMode};
use uuid::Uuid;

use super::{Actor, PendingSteer, TurnResult};
use crate::{DriverError, Reply};

impl Actor {
    /// Sends the message into the running turn. Without a turn the caller gets `NoActiveTurn` and sends a prompt.
    pub(super) async fn start_steer(&mut self, input: PromptInput, reply: Reply<SteerMode>) -> bool {
        if self.turn.is_none() {
            let _ = reply.send(Err(DriverError::NoActiveTurn));
            return true;
        }
        if !input.attachments.is_empty() {
            let _ = reply.send(Err(DriverError::Unsupported("attachments in a steering message".to_owned())));
            return true;
        }
        if self.steer.is_some() {
            let _ = reply.send(Err(DriverError::Busy));
            return true;
        }
        let message = TranscriptItem::UserMessage {
            id: MessageId::new(Uuid::now_v7().to_string()),
            text: input.text.clone(),
            attachments: Vec::new(),
        };
        if !self.emit(SessionEventKind::ItemAdded(message)).await {
            return false;
        }
        let session = self.session.clone();
        let done = self.steer_done.0.clone();
        tokio::spawn(async move {
            let _ = done.send(session.side_prompt(format!("/steer {}", input.text)).await).await;
        });
        self.steer = Some(PendingSteer { reply: Some(reply), as_turn: false });
        true
    }

    /// Hermes answered the steer message: at once while the turn ran, or after running it as a turn of its own.
    pub(super) async fn finish_steer(&mut self, result: TurnResult) -> bool {
        let Some(mut steer) = self.steer.take() else { return true };
        let outcome = match (&result, steer.as_turn) {
            (Ok(_), false) => Ok(SteerMode::Steered),
            (Ok(_), true) => Ok(SteerMode::SentAsPrompt),
            (Err(error), _) => Err(DriverError::Protocol(error.to_string())),
        };
        if let Some(reply) = steer.reply.take() {
            let _ = reply.send(outcome);
        }
        if !steer.as_turn {
            return true;
        }
        if !self.drain_ready().await {
            return false;
        }
        self.reset_pending();
        if let Ok(stop_reason) = result
            && !self.emit(SessionEventKind::TurnEnded { stop_reason }).await
        {
            return false;
        }
        self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await
    }
}
