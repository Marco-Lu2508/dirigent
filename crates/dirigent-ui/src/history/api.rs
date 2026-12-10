//! History requests. Thin wrappers over the shared `post` helper, one per HI-H22 route the browser uses.

use dirigent_protocol::api::{
    Ack, HistoryListRequest, HistoryListResponse, HistoryRef, HistoryRefreshRequest, HistorySearchRequest,
    HistorySearchResponse, HistoryStatusResponse, HistoryTranscriptResponse,
};
use dirigent_protocol::routes::{
    HISTORY_LIST, HISTORY_OPEN, HISTORY_REFRESH, HISTORY_SEARCH, HISTORY_STATUS, HISTORY_TRANSCRIPT,
};
use dirigent_types::SessionInfo;
use serde_json::json;

use crate::api::{CommandError, post};

/// Opens a history session as a Dirigent session (`history/open`); the agent resumes on the first message.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses (for example a sub-agent session).
pub async fn open(csrf: &str, key: &str) -> Result<SessionInfo, CommandError> {
    let body = HistoryRef { key: key.to_owned() };
    post(HISTORY_OPEN, Some(csrf), &body).await
}

/// One page of sessions, newest first (`history/list`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn list(csrf: &str, request: &HistoryListRequest) -> Result<HistoryListResponse, CommandError> {
    post(HISTORY_LIST, Some(csrf), request).await
}

/// Full-text search over the index (`history/search`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn search(
    csrf: &str,
    request: &HistorySearchRequest,
) -> Result<HistorySearchResponse, CommandError> {
    post(HISTORY_SEARCH, Some(csrf), request).await
}

/// One session's transcript, read live from the agent's store (`history/transcript`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses; an unknown key is a 404.
pub async fn transcript(csrf: &str, key: &str) -> Result<HistoryTranscriptResponse, CommandError> {
    let body = HistoryRef { key: key.to_owned() };
    post(HISTORY_TRANSCRIPT, Some(csrf), &body).await
}

/// Index revision, progress and per-source problems (`history/status`).
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn status(csrf: &str) -> Result<HistoryStatusResponse, CommandError> {
    post(HISTORY_STATUS, Some(csrf), &json!({})).await
}

/// Queues a rescan of every source (`history/refresh`). The index then grows its revision, which the page
/// watches and refetches on; the response only acknowledges that the rescan was queued.
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures and non-2xx responses.
pub async fn refresh(csrf: &str, request: &HistoryRefreshRequest) -> Result<Ack, CommandError> {
    post(HISTORY_REFRESH, Some(csrf), request).await
}
