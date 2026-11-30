//! Translation of agent events and the session's terminal transitions: failure and close.

use dirigent_acp::AcpError;
use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{SessionEventKind, SessionState};

use super::Actor;

impl Actor {
    /// Forwards one agent update. Tracks pending permission requests to keep `AwaitingPermission` and `Running`
    /// in step with them. Returns whether the session continues.
    pub(super) async fn forward_update(&mut self, kind: SessionEventKind) -> bool {
        match &kind {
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

    /// The agent went away: reports the cause and the failed state. Returns `false`, which ends the session.
    pub(super) async fn fail(&mut self, reason: String) -> bool {
        let notice = TranscriptItem::Notice { level: NoticeLevel::Error, text: reason.clone() };
        if self.emit(SessionEventKind::ItemAdded(notice)).await {
            self.emit(SessionEventKind::StateChanged(SessionState::Failed { reason })).await;
        }
        false
    }

    /// Terminates the agent process and reports the session as closed. The caller ends the session afterwards.
    pub(super) async fn close(&mut self) {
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

/// Whether an error from a turn means the agent is gone, in which case the exit event decides the outcome.
pub(super) fn is_closed(error: &AcpError) -> bool {
    matches!(error, AcpError::Closed)
}
