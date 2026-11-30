//! Routes of the cross-agent history (P1-A1).

/// Sessions newest first, filtered and paged. Body: [`crate::api::HistoryListRequest`]. Response:
/// [`crate::api::HistoryListResponse`].
pub const HISTORY_LIST: &str = "/api/v1/history/list";
/// Full-text search. Body: [`crate::api::HistorySearchRequest`]. Response: [`crate::api::HistorySearchResponse`].
pub const HISTORY_SEARCH: &str = "/api/v1/history/search";
/// One session's transcript, read live from the agent's store. Body: [`crate::api::HistoryRef`]. Response:
/// [`crate::api::HistoryTranscriptResponse`]; an unknown key is `NotFound`.
pub const HISTORY_TRANSCRIPT: &str = "/api/v1/history/transcript";
/// Index revision, progress and sources. Body: empty object. Response: [`crate::api::HistoryStatusResponse`].
pub const HISTORY_STATUS: &str = "/api/v1/history/status";
/// Queue a rescan. Body: [`crate::api::HistoryRefreshRequest`]. Response: [`crate::api::Ack`].
pub const HISTORY_REFRESH: &str = "/api/v1/history/refresh";
/// Open a history session in Dirigent: creates (or returns the existing) Dirigent session for that agent and
/// working directory, with the agent's session id stored for lazy resume. Body: [`crate::api::HistoryRef`].
/// Response: [`dirigent_types::SessionInfo`].
pub const HISTORY_OPEN: &str = "/api/v1/history/open";
