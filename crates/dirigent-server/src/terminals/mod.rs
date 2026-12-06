//! Server terminal service (P2 TERM7): the terminal manager in `AppState`, the REST routes and the WebSocket stream.
//!
//! Ownership has two layers. The manager checks the chat session of every terminal. This module also records the
//! paired client (the token digest of its session cookie) that created the terminal, so a second paired client
//! cannot read or write it. Both mismatches answer 404, so terminal ids are not probeable.

mod api;
mod program;
mod ws;

pub(crate) use program::script_command;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard, PoisonError};

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_store::AuthSession;
use dirigent_term::TermError;
use dirigent_term::manager::{ClientId, ManagerConfig, TerminalManager};
use dirigent_types::{GlobalEvent, SessionId, TerminalEvent, TerminalId, TerminalState};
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

/// The terminal service: one per server, stored in `AppParts`.
pub struct TerminalService {
    manager: Arc<TerminalManager>,
    hub: Arc<EventHub>,
    owners: StdMutex<HashMap<TerminalId, Owner>>,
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
            next_client: AtomicU64::new(1),
        })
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
