//! Routes of the log viewer (P2). Every entry was redacted before it was stored. Bodies and responses are in
//! [`crate::api::logs`].

/// One page of log entries, filtered by `q`, `level`, `since` and `limit`. Body: none (GET, query string).
/// Response: [`crate::api::LogPage`].
pub const LOG_QUERY: &str = "/api/v1/logs";
/// Clear the log ring. The UI asks for confirmation; the server writes an audit log entry. Body: none (DELETE).
/// Response: 204.
pub const LOG_CLEAR: &str = "/api/v1/logs";
/// Download the redacted entries as JSON lines. Body: none (GET). Response: `application/x-ndjson`.
pub const LOG_DOWNLOAD: &str = "/api/v1/logs/download";
