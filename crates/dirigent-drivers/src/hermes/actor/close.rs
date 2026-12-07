//! Ends and transitions of a session: finished turns, agent events, replayed history, failure and close.

use std::time::Duration;

use dirigent_acp::{AcpError, AcpEvent};
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{SessionEventKind, SessionState, StopReason};
use tokio::time::{Instant, timeout};

use super::clarify::is_clarify;
use super::{Actor, TurnResult};

/// How long a failed turn waits for the events the client emitted with the error.
const ERROR_SETTLE: Duration = Duration::from_millis(30);
/// How long a close waits for the cancelled turn to end.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// Silence that ends the replay of a loaded session's history.
const REPLAY_QUIET: Duration = Duration::from_millis(100);
/// Most time the replay may take.
const REPLAY_LIMIT: Duration = Duration::from_secs(30);

impl Actor {
    /// Handles one event from the ACP client. Returns whether the session continues.
    pub(super) async fn handle_agent_event(&mut self, event: AcpEvent) -> bool {
        match event {
            AcpEvent::Exited { reason } => self.fail(reason).await,
            AcpEvent::Update(kind) => self.forward_update(kind).await,
        }
    }

    /// Forwards the history of a loaded session: events are taken until the agent has been quiet for a moment.
    pub(super) async fn forward_replay(&mut self) -> bool {
        let deadline = Instant::now() + REPLAY_LIMIT;
        while Instant::now() < deadline {
            match timeout(REPLAY_QUIET, self.agent_events.recv()).await {
                Ok(Some(event)) => {
                    if !self.handle_agent_event(event).await {
                        return false;
                    }
                }
                Ok(None) => return self.fail("agent event stream ended".to_owned()).await,
                Err(_quiet) => break,
            }
        }
        true
    }

    /// Ends a turn: forwards the updates still queued, then reports the end and returns to `Idle`.
    pub(super) async fn finish_turn(&mut self, result: TurnResult) -> bool {
        match result {
            Ok(stop_reason) => {
                if !self.drain_ready().await {
                    return false;
                }
                self.reset_pending();
                if !self.emit(SessionEventKind::TurnEnded { stop_reason }).await {
                    return false;
                }
                // A steer message Hermes has not answered yet is being run as a turn of its own.
                if let Some(steer) = self.steer.as_mut() {
                    steer.as_turn = true;
                    return self.emit(SessionEventKind::StateChanged(SessionState::Running)).await;
                }
                self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await
            }
            // The viewer is gone. Its `Exited` event, or the end of the event stream, ends the session.
            Err(AcpError::Closed) => true,
            Err(error) => {
                // The client reports Hermes' recovery text as an event of its own, through another task: give it a
                // moment to arrive so that it comes before the return to `Idle`.
                tokio::time::sleep(ERROR_SETTLE).await;
                if !self.drain_ready().await {
                    return false;
                }
                self.reset_pending();
                // Hermes' recovery text (`/discard <id>`) was already shown as an error notice by the ACP client.
                if !error.to_string().contains("/discard") {
                    let notice =
                        TranscriptItem::Notice { level: NoticeLevel::Error, text: error.to_string() };
                    if !self.emit(SessionEventKind::ItemAdded(notice)).await {
                        return false;
                    }
                }
                self.emit(SessionEventKind::StateChanged(SessionState::Idle)).await
            }
        }
    }

    pub(super) fn reset_pending(&mut self) {
        self.pending.clear();
        self.awaiting = false;
    }

    /// Forwards the agent events that are already queued. Returns whether the session continues.
    pub(super) async fn drain_ready(&mut self) -> bool {
        while let Ok(event) = self.agent_events.try_recv() {
            if !self.handle_agent_event(event).await {
                return false;
            }
        }
        true
    }

    /// Forwards one agent update, keeping `AwaitingPermission` and `Running` in step with the pending requests.
    async fn forward_update(&mut self, kind: SessionEventKind) -> bool {
        match &kind {
            // A clarify question with a registered dialog becomes a question item (`dialog.rs`).
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request))
                if is_clarify(request) && !self.dialogs.is_empty() =>
            {
                self.open_dialog(request).await
            }
            // The permission request of a dialog the actor answered: the transcript never held it.
            SessionEventKind::PermissionResolved { id, .. } if self.answered.remove(id) => true,
            // The agent side ended the permission request of an open dialog (turn cancelled): the dialog is dismissed.
            SessionEventKind::PermissionResolved { id, .. }
                if self.dialog.as_ref().is_some_and(|dialog| &dialog.permission == id) =>
            {
                self.dismiss_dialog().await
            }
            SessionEventKind::ItemAdded(TranscriptItem::PermissionRequest(request)) => {
                self.pending.insert(request.id.clone());
                if !self.emit(kind.clone()).await {
                    return false;
                }
                self.awaiting = true;
                self.emit(SessionEventKind::StateChanged(SessionState::AwaitingPermission)).await
            }
            SessionEventKind::PermissionResolved { id, .. } => {
                self.pending.remove(id);
                if !self.emit(kind.clone()).await {
                    return false;
                }
                if self.pending.is_empty() && self.awaiting {
                    self.awaiting = false;
                    return self.emit(SessionEventKind::StateChanged(SessionState::Running)).await;
                }
                true
            }
            _ => self.emit(kind).await,
        }
    }

    /// The viewer exited: the turn may still run in Hermes, so the notice says so. Returns `false`, which ends the
    /// session.
    pub(super) async fn fail(&mut self, reason: String) -> bool {
        let text = format!(
            "The Hermes viewer exited ({reason}). A turn may still be running in Hermes; resume the session to continue."
        );
        let notice = TranscriptItem::Notice { level: NoticeLevel::Warning, text };
        if self.emit(SessionEventKind::ItemAdded(notice)).await {
            self.emit(SessionEventKind::StateChanged(SessionState::Failed { reason })).await;
        }
        false
    }

    /// Ends the session on request. A running turn is cancelled and given up to five seconds to end first.
    pub(super) async fn close(&mut self) {
        if let Some(receiver) = self.turn.take() {
            if let Err(error) = self.session.cancel().await {
                tracing::warn!(%error, "cancel was not delivered");
            }
            let stop_reason = match timeout(CLOSE_WAIT, receiver).await {
                Ok(Ok(Ok(reason))) => reason,
                _ => StopReason::Cancelled,
            };
            if self.drain_ready().await {
                self.emit(SessionEventKind::TurnEnded { stop_reason }).await;
            }
        }
        self.session.shutdown().await;
        if self.emit(SessionEventKind::StateChanged(SessionState::Closed)).await {
            self.emit(SessionEventKind::Closed).await;
        }
    }

    /// Sends one event to the consumer. Returns `false` if the consumer dropped the event channel.
    pub(super) async fn emit(&self, kind: SessionEventKind) -> bool {
        self.events.send(kind).await.is_ok()
    }
}
