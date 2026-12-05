//! Terminals: a shell that the server runs on a PTY and attaches to a chat session (P2 decisions D3 and D4). The
//! wire types here carry screen damage (`TermFrame`, `TermSnapshot`), never raw PTY bytes. The PTY and the emulator
//! live in `dirigent-term`; this crate only describes the data they exchange.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::{ProjectId, SessionId};

/// Identifier of a terminal. The server generates it; on the wire it is an opaque string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TerminalId(pub String);

impl TerminalId {
    /// Wraps any string-like value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TerminalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Lifecycle of a terminal. `Exited` means the child ended and the screen is kept for reading; `Closed` means the
/// terminal was removed and only a `TerminalEvent::Closed` announces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalState {
    /// The child process is alive.
    Running,
    /// The child process ended; its exit code is in [`TerminalInfo::exit_code`].
    Exited,
    /// The terminal was closed by a client or reaped by the server.
    Closed,
}

/// Metadata of one terminal, as listed and announced to clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TerminalInfo {
    /// Identifier of the terminal.
    pub id: TerminalId,
    /// The chat session the terminal belongs to.
    pub session: SessionId,
    /// The project whose folder the terminal started in, if any.
    pub project: Option<ProjectId>,
    /// Short label shown in the tab, for example the shell name.
    pub title: String,
    /// Working directory relative to the project root; empty for the root itself.
    pub cwd_rel: String,
    /// Current number of columns.
    pub cols: u16,
    /// Current number of rows.
    pub rows: u16,
    /// Lifecycle state.
    pub state: TerminalState,
    /// Exit code of the child once it ended; a signal number plus 128 when it was killed by a signal.
    pub exit_code: Option<i32>,
    /// Whether the terminal runs inside the project's sandbox container (P2 decision D8).
    pub sandbox: bool,
    /// Creation time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
}

/// Size of the emulated screen in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TermSize {
    /// Number of columns, 1 to 500.
    pub cols: u16,
    /// Number of rows, 1 to 500.
    pub rows: u16,
}

/// A colour of a cell: the terminal default, a 256-colour palette index, or a 24-bit RGB value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    /// The terminal's default foreground or background.
    #[default]
    Default,
    /// An index into the 256-colour palette.
    Indexed(u8),
    /// A 24-bit colour: red, green, blue.
    Rgb(u8, u8, u8),
}

/// Position and visibility of the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CursorState {
    /// Row of the cursor, starting at 0.
    pub row: u16,
    /// Column of the cursor, starting at 0.
    pub col: u16,
    /// Whether the cursor is shown.
    pub visible: bool,
}

/// A run of cells of one row that share their attributes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CellRun {
    /// Column of the first cell of the run.
    pub col: u16,
    /// Text of the run. A wide character occupies one entry here and its spacer cell is not part of any run.
    pub text: String,
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// Attribute bits (bold, italic, underline, inverse and similar) as the emulator reports them.
    pub flags: u16,
}

/// The changed cells of one row, as runs in column order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct RowDamage {
    /// Row index, starting at 0.
    pub row: u16,
    /// The runs of the row, in column order.
    pub runs: Vec<CellRun>,
}

/// One screen-diff frame: the rows that changed since the previous frame, and the cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TermFrame {
    /// Sequence number; increases by one per frame of a terminal.
    pub seq: u64,
    /// Changed rows.
    pub rows: Vec<RowDamage>,
    /// Cursor after this frame.
    pub cursor: CursorState,
    /// Whether the alternate screen is active.
    pub alt_screen: bool,
}

/// The full visible screen of a terminal; sent on attach or when the client fell behind the frame ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct TermSnapshot {
    /// Sequence number the snapshot is taken at; frames after it are applied on top.
    pub seq: u64,
    /// Number of columns.
    pub cols: u16,
    /// Number of rows.
    pub rows: u16,
    /// Every visible row with its runs.
    pub rows_content: Vec<RowDamage>,
    /// Cursor at the snapshot.
    pub cursor: CursorState,
    /// Whether the alternate screen is active.
    pub alt_screen: bool,
    /// Number of scrollback lines above the visible screen.
    pub history_lines: u32,
}

/// Terminal text attached to the next prompt of a session (P2 decision D5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct AttachExcerpt {
    /// The terminal the text was taken from.
    pub terminal: TerminalId,
    /// Size of `text` in bytes.
    pub bytes: u32,
    /// Whether the selection was cut at the size limit.
    pub truncated: bool,
    /// The text, without ANSI sequences and with trailing spaces trimmed per row.
    pub text: String,
}

/// An event about terminals. JSON: `{"type": "<snake_case name>", "data": <payload>}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum TerminalEvent {
    /// A terminal was created.
    Created(TerminalInfo),
    /// The lifecycle state of a terminal changed.
    StateChanged(TerminalId, TerminalState),
    /// The screen of a terminal changed.
    Frame(TerminalId, TermFrame),
    /// A terminal was closed or reaped.
    Closed(TerminalId),
}

/// Settings of the terminal service (`Settings.terminal`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TerminalSettings {
    /// Shell to start; `None` uses `$SHELL` and falls back to `/bin/sh`.
    pub shell: Option<String>,
    /// Scrollback lines kept per terminal, 1,000 to 10,000. Default 10,000.
    pub scrollback: u32,
    /// Minutes an exited terminal with no client attached is kept before it is reaped, 5 to 1,440. Default 30.
    pub idle_minutes: u32,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self { shell: None, scrollback: 10_000, idle_minutes: 30 }
    }
}
