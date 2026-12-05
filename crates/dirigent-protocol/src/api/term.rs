//! Request and response bodies of the terminal routes (`routes/term.rs`). Every body derives `Debug, Clone, PartialEq,
//! Eq, Serialize, Deserialize`. Limits (input size, grid size) are enforced by the server; the field docs name them.

use dirigent_types::{ProjectId, SessionId};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::TERM_CREATE`]: a new terminal for a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCreate {
    /// The chat session the terminal belongs to.
    pub session: SessionId,
    /// Project whose folder the terminal starts in; `None` uses the session's own folder.
    #[serde(default)]
    pub project: Option<ProjectId>,
    /// Working directory relative to the project root; `None` is the root. Must resolve inside it.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Shell to start; `None` uses the terminal settings.
    #[serde(default)]
    pub shell: Option<String>,
    /// Run inside the project's sandbox container (P2 decision D8).
    #[serde(default)]
    pub sandbox: bool,
}

/// Body of [`crate::routes::TERM_INPUT`]: bytes typed into the terminal, base64 encoded. At most 64 KiB decoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermInput {
    /// Base64 (standard alphabet) of the input bytes.
    pub data_b64: String,
}

/// Body of the WebSocket message a client sends on [`crate::routes::TERM_STREAM`] to acknowledge applied frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermAck {
    /// Highest sequence number the client has applied.
    pub seq: u64,
}

/// A cell position on the emulated grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermPos {
    /// Row, starting at 0.
    pub row: u16,
    /// Column, starting at 0.
    pub col: u16,
}

/// Body of [`crate::routes::TERM_EXTRACT`]: the selected range to attach to the next prompt (P2 decision D5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermExtract {
    /// First cell of the selection.
    pub from: TermPos,
    /// Last cell of the selection, inclusive.
    pub to: TermPos,
}
