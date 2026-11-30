//! Composer keyboard shortcuts.
//!
//! Chord grammar: `Mod+Enter`; modifiers `Mod`, `Ctrl`, `Alt`, `Shift`, `Meta` (aliases `Control`, `Option`, `Cmd`,
//! `Command`; `Mod` is Cmd on macOS and Ctrl elsewhere); one key: `Enter`, `Escape`, `Tab`, `Space`, `Backspace`,
//! `Delete`, the arrow keys, `Home`, `End`, `PageUp`, `PageDown`, `F1` to `F12`, or one character. `Chord::parse`,
//! `Chord::canonical` and `ShortcutSettings::validate` are added by CV-01 with the signatures in
//! `docs/plans/P1-conversation-contract.md` section 1; this file fixes the shape.

use serde::{Deserialize, Serialize};

/// A parsed key chord.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)]
pub struct Chord {
    /// The platform's command modifier (`Mod`).
    pub modkey: bool,
    /// Control.
    pub ctrl: bool,
    /// Alt (Option).
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Meta (Cmd, Windows key).
    pub meta: bool,
    /// The key, in its canonical spelling.
    pub key: String,
}

/// A shortcut that does not parse, or two shortcuts that collide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutError {
    /// The chord does not parse; holds the text.
    Invalid(String),
    /// Two actions share a chord; holds a message naming both.
    Conflict(String),
}

impl std::fmt::Display for ShortcutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(text) => write!(f, "not a valid shortcut: {text}"),
            Self::Conflict(message) => write!(f, "shortcut conflict: {message}"),
        }
    }
}

impl std::error::Error for ShortcutError {}

/// Composer shortcuts, as chord strings. `send` and `queue` may be equal: one applies while idle, the other
/// while a turn runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShortcutSettings {
    /// Send while idle. Default `Enter`.
    pub send: String,
    /// Insert a line break. Default `Shift+Enter`.
    pub newline: String,
    /// Queue while a turn runs. Default `Enter`.
    pub queue: String,
    /// Steer while a turn runs. Default `Mod+Enter`.
    pub steer: String,
    /// Cancel the running turn. Default `Escape`.
    pub cancel: String,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            send: "Enter".to_owned(),
            newline: "Shift+Enter".to_owned(),
            queue: "Enter".to_owned(),
            steer: "Mod+Enter".to_owned(),
            cancel: "Escape".to_owned(),
        }
    }
}
