//! Forked sessions. A fork copies the source's events up to an anchor, replays them as text, and starts a fresh
//! driver. The replay is stored as pending context and handed to the first accepted prompt.

mod cut;
mod replay;

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::routing::post;
use dirigent_protocol::api::{ErrorCode, ForkAnchor, ForkRequest, ForkResponse};
use dirigent_protocol::routes;
use dirigent_store::StoreError;
use dirigent_types::{
    AttachmentId, ForkKind, ForkOrigin, NoticeLevel, SessionEvent, SessionEventKind, SessionId, SessionInfo,
    SessionState, Transcript, TranscriptItem,
};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::{blocking, now_ms};

pub use cut::{ForkCut, ForkError, cut_events};
pub use replay::build_replay;

impl From<ForkError> for HttpError {
    fn from(err: ForkError) -> Self {
        let code = match err {
            ForkError::TurnRunning => ErrorCode::Conflict,
            ForkError::UnknownMessage => ErrorCode::NotFound,
            ForkError::WrongKind => ErrorCode::BadRequest,
        };
        HttpError::new(code, err.to_string())
    }
}

/// The hidden context a fork still owes its next prompt, taken for the prompt about to be sent.
#[must_use]
pub fn take_pending_context(state: &AppState, id: &SessionId) -> Option<String> {
    state.store.pending_context(id).unwrap_or_else(|err| {
        tracing::error!(session = %id, error = %err, "could not read the pending fork context");
        None
    })
}

/// Marks the pending context of a session as delivered, after the prompt carrying it was accepted.
pub fn context_delivered(state: &AppState, id: &SessionId) {
    if let Err(err) = state.store.clear_pending_context(id) {
        tracing::error!(session = %id, error = %err, "could not clear the delivered fork context");
    }
}

/// `POST /api/v1/sessions/fork`: starts a new session from a source session at an anchor.
///
/// # Errors
///
/// `NotFound` for an unknown source or anchor, `Conflict` while the anchored reply runs, `BadRequest` for an anchor of
/// the wrong kind, `AgentUnavailable` when the source's agent is unavailable.
pub async fn fork_session(
    State(state): State<AppState>,
    Json(req): Json<ForkRequest>,
) -> Result<Json<ForkResponse>, HttpError> {
    Ok(Json(start_fork(&state, req).await?))
}

/// The fork routes.
pub(crate) fn router() -> axum::Router<AppState> {
    axum::Router::new().route(routes::FORK_SESSION, post(fork_session))
}

async fn start_fork(state: &AppState, req: ForkRequest) -> Result<ForkResponse, HttpError> {
    // Read the source under its lock when it is live, so the copied events match what is stored.
    let source_lock = state.sessions.lock_of(&req.session_id);
    let _guard = match &source_lock {
        Some(lock) => Some(lock.lock().await),
        None => None,
    };
    let store = Arc::clone(&state.store);
    let source_id = req.session_id.clone();
    let (source, events, source_sandbox) = blocking(move || {
        let source = store
            .get_session(&source_id)?
            .ok_or_else(|| StoreError::SessionNotFound(source_id.to_string()))?;
        let events = store.load_events(&source_id)?;
        let sandbox = store.session_sandbox(&source_id)?.unwrap_or(None);
        Ok((source, events, sandbox))
    })
    .await?;

    let cut = cut_events(&events, &req.anchor)?;
    let (anchor_id, kind) = match &req.anchor {
        ForkAnchor::AfterReply { message_id } => (message_id.clone(), ForkKind::AfterReply),
        ForkAnchor::BeforeMessage { message_id } => (message_id.clone(), ForkKind::BeforeMessage),
    };
    let mut transcript = Transcript::new();
    for event in &cut.events {
        transcript.apply(event);
    }
    let max_chars =
        usize::try_from(state.settings.get().conversation.fork_replay_max_chars).unwrap_or(usize::MAX);
    let replay = build_replay(&transcript.items, max_chars);
    let attachment_ids: Vec<AttachmentId> = transcript
        .items
        .iter()
        .flat_map(|item| match item {
            TranscriptItem::UserMessage { attachments, .. } => {
                attachments.iter().map(|meta| meta.id.clone()).collect::<Vec<_>>()
            }
            _ => Vec::new(),
        })
        .collect();

    // The fork attaches exactly like the source ran: prepare through the directory with the source's
    // stored sandbox choice (container again for a sandboxed source, preflight re-check included),
    // never a plain host driver blind to that choice.
    let prepared = state
        .sessions
        .prepare_agent(&source.agent_id, std::path::Path::new(&source.cwd), source_sandbox)
        .await?;

    let now = now_ms();
    let info = SessionInfo {
        id: SessionId::new(uuid::Uuid::now_v7().to_string()),
        agent_id: source.agent_id.clone(),
        title: format!("{} (fork)", source.title),
        cwd: source.cwd.clone(),
        state: SessionState::Starting,
        created_at_ms: now,
        updated_at_ms: now,
        project_id: source.project_id.clone(),
        archived_at_ms: None,
        forked_from: Some(ForkOrigin {
            session_id: source.id.clone(),
            title: source.title.clone(),
            anchor: anchor_id,
            kind,
        }),
        activity: None,
        agent_session_id: None,
        profile: source.profile.clone(),
    };
    let notice = SessionEventKind::ItemAdded(TranscriptItem::Notice {
        level: NoticeLevel::Info,
        text: format!(
            "Forked from {}. The agent receives the visible conversation as text with your first message; file \
             changes are not reverted.",
            source.title
        ),
    });

    // Stored in one transaction: Created first, then the copied events, then the notice. The fork's row
    // carries the source's sandbox choice, so its own later resume re-applies it like any session.
    let mut stored = vec![SessionEventKind::Created(info.clone())];
    stored.extend(cut.events.iter().cloned());
    stored.push(notice.clone());
    let store = Arc::clone(&state.store);
    let row = info.clone();
    blocking(move || {
        store.create_fork(&row, &stored, replay.as_deref(), &attachment_ids)?;
        store.set_session_sandbox(&row.id, source_sandbox)
    })
    .await?;

    // Live entry first, then publish under the fork's own lock: a transcript read takes the same lock
    // and reads its sequence inside it, so `Created` can neither be numbered after a reader's snapshot
    // nor slip between a snapshot and its sequence.
    state.sessions.launch_fork(&info, prepared);
    if let Some(lock) = state.sessions.lock_of(&info.id) {
        let _guard = lock.lock().await;
        for kind in [SessionEventKind::Created(info.clone()), notice] {
            state.sessions.hub().publish(SessionEvent { session_id: info.id.clone(), kind });
        }
    } else {
        for kind in [SessionEventKind::Created(info.clone()), notice] {
            state.sessions.hub().publish(SessionEvent { session_id: info.id.clone(), kind });
        }
    }
    Ok(ForkResponse { session: info, prefill: cut.prefill })
}
