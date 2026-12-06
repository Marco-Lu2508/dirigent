//! Request and response bodies of the search service (P2). Content matches stream as
//! `GlobalEvent::Search`; these bodies start, cancel and report on the streams and the path index.

use dirigent_types::{FileMatch, SearchOptions};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::SEARCH_FILES`]: fuzzy file finder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchFilesRequest {
    /// Project identifier.
    pub root: String,
    /// The text typed in the finder.
    pub query: String,
    /// Most matches to return; the server caps it at 100.
    pub limit: u32,
}

/// Response of [`crate::routes::SEARCH_FILES`], best score first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchFilesResponse {
    /// The best matches.
    pub matches: Vec<FileMatch>,
}

/// Body of [`crate::routes::SEARCH_CONTENT_START`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchContentRequest {
    /// Project identifier.
    pub root: String,
    /// The query, a literal or a regular expression per `options.regex`.
    pub query: String,
    /// Search options.
    pub options: SearchOptions,
}

/// Response of [`crate::routes::SEARCH_CONTENT_START`]. Events carry this id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchStartResponse {
    /// Identifier of the stream.
    pub search_id: String,
}

/// Body of [`crate::routes::SEARCH_CONTENT_CANCEL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchCancelRequest {
    /// The stream to cancel.
    pub search_id: String,
}

/// Body of [`crate::routes::SEARCH_INDEX_STATUS`] and [`crate::routes::SEARCH_INDEX_REBUILD`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchIndexRequest {
    /// Project identifier.
    pub root: String,
}

/// Response of [`crate::routes::SEARCH_INDEX_STATUS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexStatus {
    /// Files in the index.
    pub files: u64,
    /// `true` while a build runs.
    pub building: bool,
    /// Milliseconds since the Unix epoch of the last complete build; `None` before the first one.
    pub built_at_ms: Option<i64>,
}
