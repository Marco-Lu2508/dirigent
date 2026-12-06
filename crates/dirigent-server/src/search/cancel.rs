//! `SEARCH_CONTENT_CANCEL` and the table of active content searches: the per-session cap, the owner check and the
//! cancellation of a session's searches when its last event stream closes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Extension;
use axum::Json;
use axum::extract::State;
use dirigent_protocol::api::{Ack, ErrorCode, SearchCancelRequest};
use dirigent_search::CancelToken;
use dirigent_store::AuthSession;

use super::MAX_ACTIVE_PER_SESSION;
use crate::app::AppState;
use crate::error::HttpError;

/// One active content search: its owner (the session token hash) and its cancellation flag.
struct Active {
    owner: String,
    cancel: CancelToken,
}

/// Active content searches by search id, and the number of open event streams per owner.
#[derive(Default)]
pub struct StreamTable {
    active: Mutex<HashMap<String, Active>>,
    sockets: Mutex<HashMap<String, usize>>,
}

impl StreamTable {
    /// Reserves a slot for search `id` of `owner`.
    ///
    /// # Errors
    ///
    /// 429 `RateLimited` when `owner` already has [`MAX_ACTIVE_PER_SESSION`] active searches. The count and the insert
    /// happen under one lock, so concurrent starts cannot exceed the cap.
    pub fn reserve(&self, owner: &str, id: &str, cancel: CancelToken) -> Result<(), HttpError> {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        let mine = active.values().filter(|a| a.owner == owner).count();
        if mine >= MAX_ACTIVE_PER_SESSION {
            return Err(HttpError::new(ErrorCode::RateLimited, "too many active searches"));
        }
        active.insert(id.to_owned(), Active { owner: owner.to_owned(), cancel });
        Ok(())
    }

    /// Drops search `id` when it belongs to `owner`. Idempotent.
    pub fn finish(&self, owner: &str, id: &str) {
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if active.get(id).is_some_and(|a| a.owner == owner) {
            active.remove(id);
        }
    }

    /// Cancels search `id` when it belongs to `owner`. Unknown, finished and foreign ids do nothing, so the answer
    /// does not reveal which searches exist.
    pub fn cancel(&self, owner: &str, id: &str) {
        let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = active.get(id).filter(|a| a.owner == owner) {
            entry.cancel.cancel();
        }
    }

    /// Number of active searches of every session.
    #[must_use]
    pub fn active_total(&self) -> usize {
        self.active.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Counts one more open event stream of `owner`. The count goes back down when the guard drops.
    pub(crate) fn open_socket(self: &Arc<Self>, owner: &str) -> super::stream::SocketGuard {
        let mut sockets = self.sockets.lock().unwrap_or_else(PoisonError::into_inner);
        *sockets.entry(owner.to_owned()).or_insert(0) += 1;
        super::stream::SocketGuard { table: Arc::clone(self), owner: owner.to_owned() }
    }

    /// Called when a stream of `owner` closes. Cancels every search of `owner` once no stream of it remains open.
    pub(crate) fn close_socket(&self, owner: &str) {
        let remaining = {
            let mut sockets = self.sockets.lock().unwrap_or_else(PoisonError::into_inner);
            let count = sockets.entry(owner.to_owned()).or_insert(0);
            *count = count.saturating_sub(1);
            let left = *count;
            if left == 0 {
                sockets.remove(owner);
            }
            left
        };
        if remaining == 0 {
            let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            for entry in active.values().filter(|a| a.owner == owner) {
                entry.cancel.cancel();
            }
        }
    }
}

/// `POST /api/v1/search/content/cancel`: cancels the search of this session. Always `Ack`.
pub async fn cancel(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    Json(req): Json<SearchCancelRequest>,
) -> Json<Ack> {
    state.search.streams.cancel(&auth.token_hash, &req.search_id);
    Json(Ack { ok: true })
}
