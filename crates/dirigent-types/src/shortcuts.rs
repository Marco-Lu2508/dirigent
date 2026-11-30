//! Composer keyboard shortcuts.
//!
//! Chord grammar: `Mod+Enter`; modifiers `Mod`, `Ctrl`, `Alt`, `Shift`, `Meta` (aliases `Control`, `Option`, `Cmd`,
//! `Command`; `Mod` is Cmd on macOS and Ctrl elsewhere); one key: `Enter`, `Escape`, `Tab`, `Space`, `Backspace`,
//! `Delete`, the arrow keys, `Home`, `End`, `PageUp`, `PageDown`, `F1` to `F12`, or one character. `Chord::parse`,
//! `Chord::canonical` and `ShortcutSettings::validate` follow the signatures in
//! `docs/plans/P1-conversation-contract.md` section 1.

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

/// Named keys of the chord grammar, in canonical spelling. Matched case-insensitively.
const NAMED_KEYS: &[&str] = &[
    "Enter",
    "Escape",
    "Tab",
    "Space",
    "Backspace",
    "Delete",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "Home",
    "End",
    "PageUp",
    "PageDown",
];

/// Canonical spelling of one key, or `None` when the text is not a key of the grammar.
fn canonical_key(text: &str) -> Option<String> {
    if let Some(name) = NAMED_KEYS.iter().find(|name| name.eq_ignore_ascii_case(text)) {
        return Some((*name).to_owned());
    }
    if let Some(digits) = text.strip_prefix(['F', 'f']) {
        let number: u8 = digits.parse().ok()?;
        if (1..=12).contains(&number) && digits == number.to_string() {
            return Some(format!("F{number}"));
        }
        return None;
    }
    let mut chars = text.chars();
    let only = chars.next()?;
    if chars.next().is_some() || only.is_control() {
        return None;
    }
    Some(only.to_ascii_lowercase().to_string())
}

impl Chord {
    /// Parses a chord such as `Mod+Enter`. Matching is case-insensitive and spaces around `+` are ignored.
    ///
    /// # Errors
    ///
    /// Returns [`ShortcutError::Invalid`] holding the whole text for an unknown or repeated modifier, a
    /// missing or unknown key, or a key that is not the last part.
    pub fn parse(text: &str) -> Result<Self, ShortcutError> {
        let invalid = || ShortcutError::Invalid(text.to_owned());
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let (key_part, modifiers) = parts.split_last().ok_or_else(invalid)?;
        let mut chord = Self { key: canonical_key(key_part).ok_or_else(invalid)?, ..Self::default() };
        for modifier in modifiers {
            let flag = match modifier.to_ascii_lowercase().as_str() {
                "mod" => &mut chord.modkey,
                "ctrl" | "control" => &mut chord.ctrl,
                "alt" | "option" => &mut chord.alt,
                "shift" => &mut chord.shift,
                "meta" | "cmd" | "command" => &mut chord.meta,
                _ => return Err(invalid()),
            };
            if *flag {
                return Err(invalid());
            }
            *flag = true;
        }
        Ok(chord)
    }

    /// The chord in its one spelling: modifiers in the order `Mod`, `Ctrl`, `Alt`, `Shift`, `Meta`, then the key.
    /// `Mod` and `Ctrl` stay distinct, as they are on the platform.
    #[must_use]
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        for (on, name) in [
            (self.modkey, "Mod"),
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.meta, "Meta"),
        ] {
            if on {
                out.push_str(name);
                out.push('+');
            }
        }
        out.push_str(&canonical_key(&self.key).unwrap_or_else(|| self.key.clone()));
        out
    }
}

impl ShortcutSettings {
    /// Checks every chord parses and that no two actions in the same group share a chord. `send` and `newline`
    /// form one group; `queue`, `steer`, `newline` and `cancel` the other, so `send` may equal `queue`.
    ///
    /// # Errors
    ///
    /// [`ShortcutError::Invalid`] for a chord that does not parse, [`ShortcutError::Conflict`] for a collision.
    pub fn validate(&self) -> Result<(), ShortcutError> {
        let canon = |text: &str| Chord::parse(text).map(|chord| chord.canonical());
        check_distinct(&[("send", canon(&self.send)?), ("newline", canon(&self.newline)?)])?;
        check_distinct(&[
            ("queue", canon(&self.queue)?),
            ("steer", canon(&self.steer)?),
            ("newline", canon(&self.newline)?),
            ("cancel", canon(&self.cancel)?),
        ])
    }
}

/// Fails with a conflict naming both actions when two entries have the same canonical chord.
fn check_distinct(entries: &[(&str, String)]) -> Result<(), ShortcutError> {
    for (index, (name_a, chord_a)) in entries.iter().enumerate() {
        for (name_b, chord_b) in &entries[index + 1..] {
            if chord_a == chord_b {
                return Err(ShortcutError::Conflict(format!("{name_a} and {name_b} both use {chord_a}")));
            }
        }
    }
    Ok(())
}
