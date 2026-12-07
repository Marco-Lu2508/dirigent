//! The glue between browser events and the pure input logic of `input.rs`: which key presses reach the terminal, the
//! terminal modes read from the grid state, newline handling of a paste and the text of a selection. Pure; no DOM.

use super::extract::selection_text;
use super::grid::Selection;
use super::input::{Paste, key_from_dom, key_to_bytes, paste_bytes};
use super::mirror::Mirror;

/// Notice shown when a paste was cut at the 64 KiB input limit.
pub const PASTE_CUT_NOTICE: &str = "The paste was longer than 64 KiB and was cut.";

/// Terminal modes the client knows about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modes {
    /// Application cursor keys (`SS3` arrows instead of `CSI`).
    pub app_cursor: bool,
    /// Bracketed paste (the text is wrapped in paste markers).
    pub bracketed_paste: bool,
}

/// The modes of a terminal from its grid. The wire carries neither DECCKM nor the bracketed-paste flag (`TermFrame` and
/// `TermSnapshot` have `alt_screen` only), so: full-screen programs on the alternate screen (vim, less, htop) switch
/// application cursor keys on when they start, so `alt_screen` stands in for DECCKM; the bracketed-paste mode cannot be
/// known and stays off, which only means a paste arrives as typed text. Both become a field read each when the protocol
/// carries the flags.
#[must_use]
pub fn modes_of(mirror: &Mirror) -> Modes {
    Modes { app_cursor: mirror.alt_screen, bracketed_paste: false }
}

/// One browser key press as the keydown handler reads it.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // The browser reports each modifier on its own.
pub struct DomKey<'a> {
    /// `KeyboardEvent.key`.
    pub name: &'a str,
    /// Control held.
    pub ctrl: bool,
    /// Alt held.
    pub alt: bool,
    /// Shift held.
    pub shift: bool,
    /// Meta (Cmd, Windows key) held.
    pub meta: bool,
    /// An IME composition is open (`isComposing`, or the composition state of the pane).
    pub composing: bool,
    /// The key was typed with `AltGr` (`getModifierState("AltGraph")`); Windows reports it as Ctrl+Alt.
    pub altgr: bool,
}

/// Bytes to send for a key press, or `None` when the press stays with the browser or the app: during a composition
/// (the text goes out on `compositionend`), with Meta (copy, paste and the browser's own chords), with `Ctrl+Shift`
/// (app chords such as the palette, design section 7) and for keys the terminal does not take.
#[must_use]
pub fn dom_key_bytes(key: &DomKey<'_>, modes: Modes) -> Option<Vec<u8>> {
    if key.composing || key.meta || (key.ctrl && key.shift) {
        return None;
    }
    // AltGr produces a character by itself; its Ctrl and Alt bits are not real modifiers.
    let (ctrl, alt) = if key.altgr { (false, false) } else { (key.ctrl, key.alt) };
    // Option on macOS composes a non-ASCII character (`Option+a` is `å`): that is typed text, not an Alt prefix.
    let alt = alt && !composed_by_alt(key.name);
    let event = key_from_dom(key.name, ctrl, alt, key.shift)?;
    key_to_bytes(&event, modes.app_cursor)
}

/// Whether `name` is one printable non-ASCII character, which an Alt press only produces by composing it.
fn composed_by_alt(name: &str) -> bool {
    let mut chars = name.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if !c.is_ascii())
}

/// Whether the press is the copy chord of the terminal: `Ctrl+Shift+C` (plain `Ctrl+C` is the interrupt byte).
#[must_use]
pub fn is_copy_chord(name: &str, ctrl: bool, shift: bool) -> bool {
    ctrl && shift && name.eq_ignore_ascii_case("c")
}

/// The bytes of a paste: line breaks become `CR` (what Enter sends), then the escape bytes are removed, the markers
/// added when `bracketed` and the whole cut at the input limit.
#[must_use]
pub fn paste_for_terminal(text: &str, bracketed: bool) -> Paste {
    let normalised = text.replace("\r\n", "\r").replace('\n', "\r");
    paste_bytes(&normalised, bracketed)
}

/// The bytes of text committed by an IME: sent as typed (no markers), cut at the input limit.
#[must_use]
pub fn committed_bytes(text: &str) -> Vec<u8> {
    paste_bytes(text, false).bytes
}

/// The text of the selection for the clipboard, or `None` when nothing is selected or the selection holds only blanks.
#[must_use]
pub fn copy_text(mirror: &Mirror, selection: Option<&Selection>) -> Option<String> {
    let text = selection_text(mirror, selection?);
    (!text.trim().is_empty()).then_some(text)
}
