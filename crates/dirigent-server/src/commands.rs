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
        DriverError::UnknownPermission(why) => HttpError::new(
            ErrorCode::NotFound,
            format!("no pending permission request matches this answer ({why})"),
        ),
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
    /// Cancels the running turn, if any. Success is reported only when a turn was really cancelled:
    /// with none running the driver answers `NoActiveTurn` (409), never a false 200.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Conflict` if the session has ended or no turn is running.
    pub async fn cancel(&self, id: &SessionId) -> Result<(), HttpError> {
        let (commands, _lock) = self.handle_of(id)?;
        let (reply, answer) = tokio::sync::oneshot::channel();
        commands
            .send(SessionCommand::Cancel { reply })
            .await
            .map_err(|_| HttpError::new(ErrorCode::Conflict, "session is closed"))?;
        match answer.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(driver_error(&err)),
            Err(_) => Err(HttpError::new(ErrorCode::Conflict, "session is closed")),
        }
    }

    /// Answers a permission request; `option_id: None` cancels it. An unknown or already-resolved
    /// request id (or an option the agent never offered) answers 404 instead of a false 200.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session or permission request, `Conflict` if the session has ended.
    pub async fn answer_permission(
        &self,
        id: &SessionId,
        request_id: PermissionRequestId,
        option_id: Option<String>,
    ) -> Result<(), HttpError> {
        let (commands, _lock) = self.handle_of(id)?;
        let (reply, answer) = tokio::sync::oneshot::channel();
        commands
            .send(SessionCommand::AnswerPermission { request_id, option_id, reply })
            .await
            .map_err(|_| HttpError::new(ErrorCode::Conflict, "session is closed"))?;
        match answer.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(driver_error(&err)),
            Err(_) => Err(HttpError::new(ErrorCode::Conflict, "session is closed")),
        }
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

    /// Returns a session's folded transcript together with the event sequence it reflects.
    ///
    /// The sequence is read *before* the snapshot, under the session lock when the session is live:
    /// `persist_and_publish` holds the same lock, so while the lock is held no driver event is appended
    /// or published, and every event published after the returned sequence reaches a client that
    /// subscribes from it (subscribe-first). Reading the sequence after the load instead would silently
    /// swallow events published in between — they would sit in the sequence but never be delivered.
    /// A session that is not live has no lock to hold; the load repeats until the sequence is stable
    /// across it, which is the same guarantee without sharing the lock with the starter.
    ///
    /// # Errors
    ///
    /// `NotFound` for an unknown session, `Internal` for store failures.
    pub async fn transcript(&self, id: &SessionId) -> Result<TranscriptResponse, HttpError> {
        self.wait_settled(id).await;
        if let Some(lock) = self.lock_of(id) {
            let _guard = lock.lock().await;
            let event_seq = self.hub().server_seq();
            let (session, transcript, detail) = self.load_transcript(id).await?;
            return Ok(TranscriptResponse { session, items: transcript.items, event_seq, detail });
        }
        // Not live here: no session lock exists to hold. Retry until no event was published across the
        // load, so the returned sequence covers exactly the events the snapshot was folded from — a
        // concurrent lazy start cannot slip its first events between snapshot and sequence.
        for _ in 0..16 {
            let event_seq = self.hub().server_seq();
            let (session, transcript, detail) = self.load_transcript(id).await?;
            if self.hub().server_seq() == event_seq {
                return Ok(TranscriptResponse { session, items: transcript.items, event_seq, detail });
            }
        }
        // Still churning after the retries: return the sequence read before the last load. Events after
        // it replay from the subscription, so nothing is lost even if the snapshot lags one batch.
        let event_seq = self.hub().server_seq();
        let (session, transcript, detail) = self.load_transcript(id).await?;
        Ok(TranscriptResponse { session, items: transcript.items, event_seq, detail })
    }

    /// Reads one session row, its folded transcript and its detail in a single blocking call.
    async fn load_transcript(
        &self,
        id: &SessionId,
    ) -> Result<(SessionInfo, dirigent_types::Transcript, dirigent_types::SessionDetail), HttpError> {
        let store = Arc::clone(self.store());
        let sid = id.clone();
        blocking(move || {
            let session = store
                .get_session(&sid)?
                .ok_or_else(|| dirigent_store::StoreError::SessionNotFound(sid.to_string()))?;
            let transcript = store.load_transcript(&sid)?;
            let detail = store.get_detail(&sid)?;
            Ok((session, transcript, detail))
        })
        .await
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
