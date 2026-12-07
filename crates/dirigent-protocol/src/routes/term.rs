//! Routes of the terminal service (P2). Bodies and responses are in [`crate::api::term`]. Every path is under
//! `/api/v1/terminals` except [`TERM_ATTACH_CLEAR`], which clears a session's pending attachment.

/// Terminals of the caller's sessions. Body: none (GET). Response: `Vec<TerminalInfo>`.
pub const TERM_LIST: &str = "/api/v1/terminals";
/// Create a terminal. Body: [`crate::api::TerminalCreate`]. Response: [`dirigent_types::TerminalInfo`].
pub const TERM_CREATE: &str = "/api/v1/terminals";
/// One terminal. Body: none (GET). Response: [`dirigent_types::TerminalInfo`].
pub const TERM_GET: &str = "/api/v1/terminals/{id}";
/// Close a terminal. Body: none (DELETE). Response: 204.
pub const TERM_CLOSE: &str = "/api/v1/terminals/{id}";
/// Send keyboard input to a terminal. Body: [`crate::api::TermInput`] (at most 64 KiB). Response: 204.
pub const TERM_INPUT: &str = "/api/v1/terminals/{id}/input";
/// Resize a terminal. Body: [`dirigent_types::TermSize`] (1..=500 each). Response: 204.
pub const TERM_RESIZE: &str = "/api/v1/terminals/{id}/resize";
/// Full visible screen. Body: none (GET). Response: [`dirigent_types::TermSnapshot`]. Readable by any paired client
/// for a script terminal (`ScriptRun::terminal_id`); every other route on a script terminal answers 404.
pub const TERM_SNAPSHOT: &str = "/api/v1/terminals/{id}/snapshot";
/// Screen-diff stream (WebSocket; query `since=<seq>`, authenticated before upgrade). Server sends
/// [`dirigent_types::TermFrame`] or [`dirigent_types::TermSnapshot`]; client sends [`crate::api::TermAck`]. Like the
/// snapshot, readable by any paired client for a script terminal.
pub const TERM_STREAM: &str = "/api/v1/terminals/{id}/stream";
/// Extract a selected range and store it as the session's pending attachment. Body: [`crate::api::TermExtract`].
/// Response: [`dirigent_types::AttachExcerpt`].
pub const TERM_EXTRACT: &str = "/api/v1/terminals/{id}/extract";
/// Clear a session's pending terminal attachment. Body: none (DELETE). Response: 204. Lives under `sessions`, not
/// `terminals`, because it acts on the session.
pub const TERM_ATTACH_CLEAR: &str = "/api/v1/sessions/{session}/pending-attachments";
