//! `SEARCH_CONTENT_START`: starts a content search on the blocking pool and streams its events to the session.

use std::sync::Arc;

use axum::Extension;
use axum::Json;
use axum::extract::State;
use dirigent_protocol::api::{SearchContentRequest, SearchStartResponse};
use dirigent_search::{CancelToken, search_content};
use dirigent_store::AuthSession;
use dirigent_types::{GlobalEvent, SearchEvent};

use super::{check_options, check_query, ready_index};
use crate::app::AppState;
use crate::error::HttpError;
use crate::files::roots::resolve_root;

/// Random 128-bit identifier of a search, as 32 lowercase hex digits.
#[must_use]
pub fn new_search_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// `POST /api/v1/search/content`: starts a search and answers its id at once. Matches arrive as
/// `GlobalEvent::Search` on the event stream of this session.
///
/// The slot is reserved before the index is touched, so a refused start does no work.
///
/// # Errors
///
/// 400 for an invalid identifier, a query over 512 characters or an option out of range, 404 for an unknown
/// project, 422 for path filters, and 429 when this session already has four active searches.
pub async fn start(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    Json(req): Json<SearchContentRequest>,
) -> Result<Json<SearchStartResponse>, HttpError> {
    check_query(&req.query)?;
    check_options(&req.options)?;
    let root = resolve_root(&state, &req.root)?;
    let search_id = new_search_id();
    let cancel = CancelToken::new();
    let owner = auth.token_hash.clone();
    state.search.streams.reserve(&owner, &search_id, cancel.clone())?;
    let index = match ready_index(&state, &req.root, Arc::clone(&root)).await {
        Ok(index) => index,
        Err(err) => {
            state.search.streams.finish(&owner, &search_id);
            return Err(err);
        }
    };
    let hub = Arc::clone(&state.hub);
    let streams = Arc::clone(&state.search.streams);
    let id = search_id.clone();
    let query = req.query;
    let options = req.options;
    tokio::spawn(async move {
        let sink_hub = Arc::clone(&hub);
        let sink_owner = owner.clone();
        let sink_id = id.clone();
        let run = tokio::task::spawn_blocking(move || {
            let sink = move |event: SearchEvent| {
                let global = GlobalEvent::Search { search_id: sink_id.clone(), event };
                sink_hub.publish_for(&sink_owner, global);
            };
            search_content(&index, &root, &query, &options, &cancel, &sink);
        });
        let _ = run.await;
        streams.finish(&owner, &id);
    });
    Ok(Json(SearchStartResponse { search_id }))
}
