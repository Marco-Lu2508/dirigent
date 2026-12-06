//! Routes of the files and search services (P2). `POST` with a JSON body and the CSRF header, except `FILES_PREVIEW`
//! and `FILES_DOWNLOAD`, which are `GET` with a query string and the session cookie. Bodies and responses are in
//! [`crate::api::files`] and [`crate::api::search`].

/// Directory listing. Body: [`crate::api::FilesListRequest`]. Response: [`crate::api::FilesListResponse`].
pub const FILES_LIST: &str = "/api/v1/files/list";
/// Version of one file. Body: [`crate::api::FilesPathRequest`]. Response: [`dirigent_types::FileVersion`].
pub const FILES_STAT: &str = "/api/v1/files/stat";
/// Open a text file. Body: [`crate::api::FilesPathRequest`]. Response: [`crate::api::FilesOpenResponse`].
pub const FILES_OPEN: &str = "/api/v1/files/open";
/// Preview bytes of an image or PDF. `GET` with `?root=&path=`. Response: the bytes with a server-chosen content type.
pub const FILES_PREVIEW: &str = "/api/v1/files/preview";
/// Sanitised Markdown preview. Body: [`crate::api::FilesPathRequest`]. Response: [`crate::api::MarkdownPreview`].
pub const FILES_MARKDOWN: &str = "/api/v1/files/markdown";
/// Office preview through the operator's converter. Body: [`crate::api::FilesPathRequest`].
/// Response: [`crate::api::OfficePreview`].
pub const FILES_OFFICE: &str = "/api/v1/files/office";
/// Download a file as an attachment. `GET` with `?root=&path=`. Response: the bytes.
pub const FILES_DOWNLOAD: &str = "/api/v1/files/download";
/// Atomic save with a version check. Body: [`crate::api::FilesSaveRequest`]. Response: [`crate::api::FilesSaveResponse`].
pub const FILES_SAVE: &str = "/api/v1/files/save";
/// Highlight spans of a line range, for the browser's fallback path. Body: [`crate::api::FilesHighlightRequest`].
/// Response: [`crate::api::FilesHighlightResponse`].
pub const FILES_HIGHLIGHT: &str = "/api/v1/files/highlight";
/// Fuzzy file finder. Body: [`crate::api::SearchFilesRequest`]. Response: [`crate::api::SearchFilesResponse`].
pub const SEARCH_FILES: &str = "/api/v1/search/files";
/// Start a content search stream. Body: [`crate::api::SearchContentRequest`].
/// Response: [`crate::api::SearchStartResponse`]; matches arrive as `GlobalEvent::Search`.
pub const SEARCH_CONTENT_START: &str = "/api/v1/search/content";
/// Cancel a content search stream. Body: [`crate::api::SearchCancelRequest`]. Response: [`crate::api::Ack`].
pub const SEARCH_CONTENT_CANCEL: &str = "/api/v1/search/content/cancel";
/// Progress of the path index. Body: [`crate::api::SearchIndexRequest`]. Response: [`crate::api::IndexStatus`].
pub const SEARCH_INDEX_STATUS: &str = "/api/v1/search/index/status";
/// Rebuild the path index. Body: [`crate::api::SearchIndexRequest`]. Response: [`crate::api::Ack`].
pub const SEARCH_INDEX_REBUILD: &str = "/api/v1/search/index/rebuild";
