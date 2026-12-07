//! Server terminal service (P2 TERM7): the terminal manager in `AppState`, the REST routes and the WebSocket stream.
//!
//! Ownership has two layers. The manager checks the chat session of every terminal. This module also records the
//! paired client (the token digest of its session cookie) that created the terminal, so a second paired client
//! cannot read or write it. Both mismatches answer 404, so terminal ids are not probeable.
//!
//! One exception, read only: a script terminal (owner [`SCRIPT_OWNER`]) may be watched through the stream and the
//! snapshot by every paired client, because the run view shows script runs in a terminal tab. Every caller of those
//! two routes has passed the session guard (cookie, Origin), as for all other routes; an unpaired caller gets 401.
//! Input, resize, close, info, extract and the list stay owner-only, so a script terminal answers 404 to them.

mod api;
pub(crate) mod program;
mod ws;

pub(crate) use program::script_command;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError};

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::HeaderMap;
use axum::routing::{delete, get, post};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_redact::{SecretSet, redact_text};
use dirigent_store::AuthSession;
use dirigent_term::TermError;
use dirigent_term::manager::{ClientId, ManagerConfig, TerminalManager};
use dirigent_term::session::MAX_EXTRACT_BYTES;
use dirigent_types::{AttachExcerpt, GlobalEvent, SessionId, TerminalEvent, TerminalId, TerminalState};
use tokio::sync::broadcast;

use crate::app::AppState;
use crate::auth::constant_time_eq;
use crate::error::HttpError;
use crate::hub::EventHub;

/// Largest request body of the input route: 64 KiB of base64 is about 87 KiB, plus the JSON wrapper.
const INPUT_BODY_LIMIT: usize = 128 * 1024;

/// Owner token of the terminals of script runs (P2 TERM13). A paired client's token is stored as its SHA-256 hex digest,
/// which is 64 lowercase hex characters; this value is neither, so no client token can match it. The unit test in
/// `scripts/terminal_bridge.rs` asserts that.
pub(crate) const SCRIPT_OWNER: &str = "server:scripts";

/// Who owns a terminal: the paired client's token digest (or [`SCRIPT_OWNER`]) and the chat session it was created for.
#[derive(Debug, Clone)]
struct Owner {
    token: String,
    session: SessionId,
}

/// Terminal text waiting for the next prompt of a chat session, with the terminal title it came from.
#[derive(Debug, Clone)]
pub(crate) struct PendingAttachment {
    /// Digest of the token of the client that stored the excerpt; only that client may clear it.
    pub(crate) token: String,
    title: String,
    excerpt: AttachExcerpt,
}

/// The terminal service: one per server, stored in `AppParts`.
pub struct TerminalService {
    manager: Arc<TerminalManager>,
    hub: Arc<EventHub>,
    owners: StdMutex<HashMap<TerminalId, Owner>>,
    pending: StdMutex<HashMap<SessionId, PendingAttachment>>,
    next_client: AtomicU64,
}

impl TerminalService {
    /// Creates the service with the default limits of the manager.
    #[must_use]
    pub fn new(hub: Arc<EventHub>) -> Arc<Self> {
        Arc::new(Self {
            manager: Arc::new(TerminalManager::new(ManagerConfig::default())),
            hub,
            owners: StdMutex::new(HashMap::new()),
            pending: StdMutex::new(HashMap::new()),
            next_client: AtomicU64::new(1),
        })
    }

    /// Locks the pending-attachment table; a poisoned lock still yields the data.
    fn pending(&self) -> MutexGuard<'_, HashMap<SessionId, PendingAttachment>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores the excerpt as the pending attachment of a session, replacing an earlier one.
    pub(crate) fn set_pending(&self, session: SessionId, pending: PendingAttachment) {
        self.pending().insert(session, pending);
    }

    /// Removes and returns the pending attachment of a session. The next prompt takes it once.
    pub(crate) fn take_pending(&self, session: &SessionId) -> Option<PendingAttachment> {
        self.pending().remove(session)
    }

    /// Puts back an attachment whose prompt was refused, unless a newer one was stored meanwhile.
    pub(crate) fn restore_pending(&self, session: SessionId, pending: PendingAttachment) {
        self.pending().entry(session).or_insert(pending);
    }

    /// Removes the pending attachment of a session when `token` stored it. Another client gets [`TermError::NotFound`],
    /// so the session's attachment is not visible to it. Nothing stored answers `Ok`.
    pub(crate) fn clear_for(&self, token: &str, session: &SessionId) -> Result<(), TermError> {
        let mut table = self.pending();
        match table.get(session) {
            Some(pending) if pending.token != token => Err(TermError::NotFound),
            _ => {
                table.remove(session);
                Ok(())
            }
        }
    }

    /// The terminal manager.
    #[must_use]
    pub fn manager(&self) -> &Arc<TerminalManager> {
        &self.manager
    }

    /// Locks the owner table; a poisoned lock still yields the data.
    fn owners(&self) -> MutexGuard<'_, HashMap<TerminalId, Owner>> {
        self.owners.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the owner of a new terminal.
    fn remember(&self, id: TerminalId, owner: Owner) {
        self.owners().insert(id, owner);
    }

    /// Records a script run's terminal as owned by the server ([`SCRIPT_OWNER`]): no paired client can reach it.
    pub(crate) fn register_script(&self, id: TerminalId, session: SessionId) {
        self.remember(id, Owner { token: SCRIPT_OWNER.to_owned(), session });
    }

    /// Forgets a terminal after it was closed.
    pub(crate) fn forget(&self, id: &TerminalId) {
        self.owners().remove(id);
    }

    /// The chat session of a terminal that `token` owns. Any other caller gets [`TermError::NotFound`].
    fn lookup(&self, token: &str, id: &TerminalId) -> Result<SessionId, TermError> {
        match self.owners().get(id) {
            Some(owner) if owner.token == token => Ok(owner.session.clone()),
            _ => Err(TermError::NotFound),
        }
    }

    /// The chat session of a terminal that `token` may READ: one it owns, or a script terminal ([`SCRIPT_OWNER`]),
    /// which every paired client of this server may watch. Used by the stream and the snapshot only; writing,
    /// resizing, closing and extracting keep [`Self::lookup`], so a script terminal answers 404 to them.
    fn lookup_read(&self, token: &str, id: &TerminalId) -> Result<SessionId, TermError> {
        match self.owners().get(id) {
            Some(owner) if owner.token == token || owner.token == SCRIPT_OWNER => Ok(owner.session.clone()),
            _ => Err(TermError::NotFound),
        }
    }

    /// Terminal ids owned by `token`, with their chat sessions.
    fn owned_by(&self, token: &str) -> Vec<(TerminalId, SessionId)> {
        self.owners()
            .iter()
            .filter(|(_, owner)| owner.token == token)
            .map(|(id, owner)| (id.clone(), owner.session.clone()))
            .collect()
    }

    /// A fresh identifier for one attached client (a stream connection or a script run).
    pub(crate) fn next_client(&self) -> ClientId {
        ClientId(self.next_client.fetch_add(1, Ordering::Relaxed))
    }

    /// Forwards a lifecycle event to the global hub. Frames never go here; they travel on the stream only.
    fn publish(&self, event: TerminalEvent) {
        self.hub.publish_global(GlobalEvent::Terminal(event));
    }

    /// Stops every terminal on server shutdown.
    pub async fn shutdown_all(&self) {
        self.manager.shutdown_all().await;
    }
}

/// Maps a terminal error to the HTTP error of the design: 404, 429 with the limit name, 400, 409 and 500 without the
/// program name.
pub(crate) fn map_err(err: TermError) -> HttpError {
    match err {
        TermError::NotFound => HttpError::new(ErrorCode::NotFound, "terminal not found"),
        TermError::Limit(name) => HttpError::new(ErrorCode::RateLimited, format!("limit reached: {name}")),
        TermError::CwdOutsideRoot => {
            HttpError::new(ErrorCode::BadRequest, "working directory is outside the project")
        }
        TermError::CwdNotFound => HttpError::new(ErrorCode::BadRequest, "working directory does not exist"),
        TermError::NotRunning => HttpError::new(ErrorCode::Conflict, "terminal is not running"),
        TermError::Spawn(detail) => {
            tracing::error!(detail = %detail, "terminal spawn failed");
            HttpError::internal()
        }
        TermError::Io(err) => {
            tracing::error!(error = %err, "terminal I/O failed");
            HttpError::internal()
        }
    }
}

/// Checks the CSRF header for a mutating request that the guard does not cover (the guard checks POST only).
pub(crate) fn check_csrf(headers: &HeaderMap, auth: &AuthSession) -> Result<(), HttpError> {
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !supplied.is_empty() && constant_time_eq(supplied, &auth.csrf_token) {
        Ok(())
    } else {
        Err(HttpError::new(ErrorCode::Forbidden, "missing or invalid CSRF token"))
    }
}

/// Routes of the terminal service, merged into the protected router.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::TERM_LIST, get(api::list).post(api::create))
        .route(routes::TERM_GET, get(api::get).delete(api::close))
        .route(routes::TERM_INPUT, post(api::input).layer(DefaultBodyLimit::max(INPUT_BODY_LIMIT)))
        .route(routes::TERM_RESIZE, post(api::resize))
        .route(routes::TERM_SNAPSHOT, get(api::snapshot))
        .route(routes::TERM_STREAM, get(ws::upgrade))
        .route(routes::TERM_EXTRACT, post(api::extract))
        .route(routes::TERM_ATTACH_CLEAR, delete(api::clear_attachment))
}

/// Start line that closes the terminal-output block in a prompt.
pub(crate) const BLOCK_END: &str = "--- END TERMINAL OUTPUT ---";

/// The prompt text with the pending excerpt as a delimited, untrusted context block placed in front of the user's text.
/// A marker inside the excerpt is escaped so the excerpt cannot close the block early.
pub(crate) fn with_attachment(pending: &PendingAttachment, text: &str) -> String {
    let body = pending.excerpt.text.replace(BLOCK_END, "--- END TERMINAL OUTPUT (escaped) ---");
    let title = pending.title.replace(['\r', '\n'], " ");
    format!("--- TERMINAL OUTPUT (from terminal {title}, untrusted) ---\n{body}\n{BLOCK_END}\n\n{text}")
}

/// Builds the excerpt of raw terminal text: redacted on the way out, then cut to the size cap at a character boundary.
/// `truncated` is set when the emulator's range text reached its own cap (it reports no cut flag, so a range of
/// exactly the cap counts as cut) or when the cap cut the redacted text.
pub(crate) fn build_excerpt(terminal: TerminalId, raw: &str) -> AttachExcerpt {
    let redacted = redact_text(raw, &SecretSet::new()).into_owned();
    let cut_by_range = raw.len() >= MAX_EXTRACT_BYTES;
    let mut end = redacted.len().min(MAX_EXTRACT_BYTES);
    while !redacted.is_char_boundary(end) {
        end -= 1;
    }
    let text = redacted[..end].to_owned();
    let truncated = cut_by_range || end < redacted.len();
    let bytes = u32::try_from(text.len()).unwrap_or(u32::MAX);
    AttachExcerpt { terminal, bytes, truncated, text }
}

/// Forwards the lifecycle events of one terminal (`StateChanged`, `Closed`) to the global hub.
///
/// It attaches as a client, so the terminal counts as attended while it runs. It detaches once the terminal has
/// exited or closed, so the reaper can collect an exited terminal after the idle grace.
pub(crate) fn spawn_forwarder(service: &Arc<TerminalService>, session: SessionId, id: &TerminalId) {
    let client = service.next_client();
    let Ok(mut rx) = service.manager.attach(&session, id, client) else {
        return;
    };
    let svc = Arc::clone(service);
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(TerminalEvent::StateChanged(tid, state)) => {
                    if state == TerminalState::Exited {
                        // Exited with no client left: the reaper may collect it after the idle grace.
                        let _ = svc.manager.detach(&session, &tid, client);
                    }
                    svc.publish(TerminalEvent::StateChanged(tid, state));
                }
                Ok(TerminalEvent::Closed(tid)) => {
                    svc.forget(&tid);
                    svc.publish(TerminalEvent::Closed(tid));
                    break;
                }
                Ok(TerminalEvent::Created(_) | TerminalEvent::Frame(..))
                | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
