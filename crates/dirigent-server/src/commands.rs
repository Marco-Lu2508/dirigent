//! Session commands: prompt, cancel, permission answers, rename, close, list and transcript.
//!
//! Commands that change a session go to its driver through the command channel. Commands that change stored state
//! (rename, close of a session that is not running) persist and publish under the session's lock, like the forwarder.

use std::sync::Arc;

use dirigent_drivers::{DriverError, SessionCommand};
use dirigent_protocol::api::{ErrorCode, ListSessionsRequest, TranscriptResponse};
use dirigent_types::{PermissionRequestId, SessionEventKind, SessionId, SessionInfo, SessionState};

use crate::app::AppState;
use crate::error::HttpError;
use crate::prompt::{PromptCall, PromptOrigin, send_prompt};
use crate::sessions::{SessionManager, blocking, now_ms};

/// Sends a prompt typed by the user. Thin caller of [`send_prompt`].
///
/// # Errors
///
/// As [`send_prompt`].
pub async fn prompt(
    state: &AppState,
    id: &SessionId,
    text: String,
    attachments: Vec<dirigent_types::AttachmentId>,
) -> Result<(), HttpError> {
    send_prompt(state, id, PromptCall { text, attachments, origin: PromptOrigin::User }).await
}

/// Maps a driver error from a command to the HTTP error a client should see.
pub(crate) fn driver_error(err: &DriverError) -> HttpError {
    match err {
        DriverError::Busy => HttpError::new(ErrorCode::Conflict, "a turn is already running"),
        DriverError::Closed => HttpError::new(ErrorCode::Conflict, "session is closed"),
        DriverError::NoActiveTurn => HttpError::new(ErrorCode::Conflict, "no turn is running"),
        DriverError::Unsupported(what) => {
            HttpError::new(ErrorCode::Unsupported, format!("this agent does not support {what}"))
        }
        DriverError::Rejected(why) => {
            HttpError::new(ErrorCode::BadRequest, format!("the agent refused: {why}"))
        }
        DriverError::AuthRequired { .. } => {
            HttpError::new(ErrorCode::AgentAuthRequired, "the agent needs a sign-in first")
        }
        other => {
            tracing::warn!(error = %other, "agent command failed");
            HttpError::new(ErrorCode::AgentUnavailable, "the agent is not responding")
        }
    }
}

impl SessionManager {
    /// Cancels the running turn, if any.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Conflict` if the session has ended.
    pub async fn cancel(&self, id: &SessionId) -> Result<(), HttpError> {
        let (commands, _lock) = self.handle_of(id)?;
        commands
            .send(SessionCommand::Cancel)
            .await
            .map_err(|_| HttpError::new(ErrorCode::Conflict, "session is closed"))
    }

    /// Answers a permission request; `option_id: None` cancels it.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Conflict` if the session has ended.
    pub async fn answer_permission(
        &self,
        id: &SessionId,
        request_id: PermissionRequestId,
        option_id: Option<String>,
    ) -> Result<(), HttpError> {
        let (commands, _lock) = self.handle_of(id)?;
        commands
            .send(SessionCommand::AnswerPermission { request_id, option_id })
            .await
            .map_err(|_| HttpError::new(ErrorCode::Conflict, "session is closed"))
    }

    /// Changes a session's title and publishes `TitleChanged`.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Internal` for store failures.
    pub async fn rename(&self, id: &SessionId, title: String) -> Result<(), HttpError> {
        let title = crate::titles::validate_title(&title)?;
        let lock = self.lock_of(id);
        let _guard = match &lock {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        let store = Arc::clone(self.store());
        let (sid, t) = (id.clone(), title.clone());
        blocking(move || store.rename_session(&sid, &t, now_ms())).await?;
        self.persist_and_publish(id, vec![SessionEventKind::TitleChanged(title)]).await
    }

    /// Stops the session's agent and records `Closed`. A session that is not running is only marked closed.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Conflict` while it is still starting, `Internal` for store failures.
    pub async fn close(&self, id: &SessionId) -> Result<(), HttpError> {
        let Some(lock) = self.lock_of(id) else {
            return self.close_stored(id).await;
        };
        let _guard = lock.lock().await;
        let commands = self.commands_of(id)?;
        // The forwarder records `StateChanged(Closed)` and `Closed` when the driver reports them; if the driver is
        // already gone, the send fails and the session is closed below.
        if commands.send(SessionCommand::Close).await.is_err() {
            return self.close_stored(id).await;
        }
        Ok(())
    }

    /// Lists sessions: active ones by default, archived ones when the request asks for them. Most recently updated first.
    ///
    /// # Errors
    ///
    /// `Internal` for store failures.
    pub async fn list(&self, request: ListSessionsRequest) -> Result<Vec<SessionInfo>, HttpError> {
        let store = Arc::clone(self.store());
        blocking(move || store.list_sessions_by(request.archived)).await
    }

    /// Returns a session's folded transcript together with the event sequence it reflects. Taken under the session
    /// lock, so the sequence matches the stored events exactly.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Internal` for store failures.
    pub async fn transcript(&self, id: &SessionId) -> Result<TranscriptResponse, HttpError> {
        self.wait_settled(id).await;
        let lock = self.lock_of(id);
        let _guard = match &lock {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        let store = Arc::clone(self.store());
        let sid = id.clone();
        let (session, transcript, detail) = blocking(move || {
            let session = store
                .get_session(&sid)?
                .ok_or_else(|| dirigent_store::StoreError::SessionNotFound(sid.to_string()))?;
            let transcript = store.load_transcript(&sid)?;
            let detail = store.get_detail(&sid)?;
            Ok((session, transcript, detail))
        })
        .await?;
        Ok(TranscriptResponse {
            session,
            items: transcript.items,
            event_seq: self.hub().server_seq(),
            detail,
        })
    }

    /// Marks a stored session that cannot be re-attached as failed, so it is never left busy.
    pub(crate) async fn fail_stored(&self, id: &SessionId, reason: &str) {
        let kinds = vec![SessionEventKind::StateChanged(SessionState::Failed { reason: reason.to_owned() })];
        if let Err(err) = self.persist_and_publish(id, kinds).await {
            tracing::error!(session = %id, error = %err.0.message, "failed to record failure");
        }
    }

    /// Marks a stored session closed without an agent: records `StateChanged(Closed)` and `Closed`.
    async fn close_stored(&self, id: &SessionId) -> Result<(), HttpError> {
        let store = Arc::clone(self.store());
        let sid = id.clone();
        let exists = blocking(move || store.get_session(&sid)).await?.is_some();
        if !exists {
            return Err(HttpError::new(ErrorCode::NotFound, "session not found"));
        }
        let kinds = vec![SessionEventKind::StateChanged(SessionState::Closed), SessionEventKind::Closed];
        self.persist_and_publish(id, kinds).await
    }

    /// The session's command channel; `Conflict` while it is still starting, `NotFound` if not running here.
    fn commands_of(&self, id: &SessionId) -> Result<tokio::sync::mpsc::Sender<SessionCommand>, HttpError> {
        self.handle_of(id).map(|(commands, _)| commands)
    }
}
