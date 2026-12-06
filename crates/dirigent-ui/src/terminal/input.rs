//! Terminal input as pure logic: key events to escape sequences, paste with bracketed-paste wrapping and the 64 KiB
//! limit, and the IME composition reducer. Nothing here touches the DOM; `mod.rs` converts browser events into these
//! types. Keys with `Ctrl-Shift-` are app chords and never reach the terminal (design section 7).

/// Largest number of bytes one input or paste sends, the same limit the server enforces (`MAX_INPUT_BYTES`).
pub const MAX_PASTE_BYTES: usize = 64 * 1024;

/// Bracketed-paste start marker, sent before the pasted text when the terminal asked for the mode.
const PASTE_START: &[u8] = b"\x1b[200~";
/// Bracketed-paste end marker, sent after the pasted text.
const PASTE_END: &[u8] = b"\x1b[201~";

/// A key of the terminal, without the browser's naming.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A printable character (after the keyboard layout was applied).
    Char(char),
    /// Enter / Return.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Escape.
    Escape,
    /// Cursor up.
    Up,
    /// Cursor down.
    Down,
    /// Cursor right.
    Right,
    /// Cursor left.
    Left,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Insert.
    Insert,
    /// Delete.
    Delete,
    /// Function key F1 to F12 (other numbers are not sent).
    F(u8),
}

/// A key press with its modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Mirrors the browser's independent modifier flags.
pub struct KeyEvent {
    /// The key.
    pub key: Key,
    /// Control held.
    pub ctrl: bool,
    /// Alt (Option) held.
    pub alt: bool,
    /// Shift held.
    pub shift: bool,
}

impl KeyEvent {
    /// A key press without modifiers.
    #[must_use]
    pub const fn plain(key: Key) -> Self {
        Self { key, ctrl: false, alt: false, shift: false }
    }
}

/// The xterm modifier parameter of a key with modifiers: `1 + shift + 2*alt + 4*ctrl`. `None` when no modifier is held.
fn modifier_param(ev: &KeyEvent) -> Option<u8> {
    let bits = u8::from(ev.shift) + 2 * u8::from(ev.alt) + 4 * u8::from(ev.ctrl);
    (bits > 0).then_some(bits + 1)
}

/// The bytes of a cursor or navigation key: `CSI <letter>` in normal mode, `SS3 <letter>` in application cursor
/// mode, `CSI 1 ; m <letter>` when a modifier is held (the modifier wins over the mode).
fn letter_key(letter: u8, ev: &KeyEvent, app_mode: bool) -> Vec<u8> {
    match modifier_param(ev) {
        Some(m) => format!("\x1b[1;{m}{}", char::from(letter)).into_bytes(),
        None if app_mode => vec![0x1b, b'O', letter],
        None => vec![0x1b, b'[', letter],
    }
}

/// The bytes of a tilde-terminated key such as `PageUp` (`CSI 5 ~`), with the xterm modifier when one is held.
fn tilde_key(number: u8, ev: &KeyEvent) -> Vec<u8> {
    match modifier_param(ev) {
        Some(m) => format!("\x1b[{number};{m}~").into_bytes(),
        None => format!("\x1b[{number}~").into_bytes(),
    }
}

/// The bytes of a function key. F1 to F4 are SS3 letters, F5 to F12 are tilde keys with the codes xterm uses.
fn function_key(n: u8) -> Option<Vec<u8>> {
    let code = match n {
        1..=4 => return Some(vec![0x1b, b'O', b'P' + (n - 1)]),
        5 => 15,
        6 => 17,
        7 => 18,
        8 => 19,
        9 => 20,
        10 => 21,
        11 => 23,
        12 => 24,
        _ => return None,
    };
    Some(format!("\x1b[{code}~").into_bytes())
}

/// The control byte of `Ctrl-<char>`: letters map to 1 to 26, `@ [ \ ] ^ _` to 0 and 27 to 31. Other characters have
/// no control byte.
fn control_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some(c as u8 - b'a' + 1),
        'A'..='Z' => Some(c as u8 - b'A' + 1),
        '@'..='_' => Some(c as u8 & 0x1f),
        _ => None,
    }
}

/// Bytes sent to the terminal for one key press, or `None` when the key sends nothing.
///
/// `app_mode` is the application cursor mode (DECCKM) of the terminal, which the mirror reports; the cursor keys then
/// use `SS3` instead of `CSI`. `Ctrl-Shift-` chords return `None`: they are reserved for the application.
#[must_use]
pub fn key_to_bytes(ev: &KeyEvent, app_mode: bool) -> Option<Vec<u8>> {
    if ev.ctrl && ev.shift && matches!(ev.key, Key::Char(_)) {
        return None;
    }
    let body: Vec<u8> = match ev.key {
        Key::Char(c) if ev.ctrl => vec![control_byte(c)?],
        Key::Char(c) => {
            let mut buf = [0u8; 4];
            c.encode_utf8(&mut buf).as_bytes().to_vec()
        }
        Key::Enter => vec![b'\r'],
        Key::Tab if ev.shift => b"\x1b[Z".to_vec(),
        Key::Tab => vec![b'\t'],
        Key::Backspace => vec![0x7f],
        Key::Escape => vec![0x1b],
        Key::Up => letter_key(b'A', ev, app_mode),
        Key::Down => letter_key(b'B', ev, app_mode),
        Key::Right => letter_key(b'C', ev, app_mode),
        Key::Left => letter_key(b'D', ev, app_mode),
        Key::Home => letter_key(b'H', ev, app_mode),
        Key::End => letter_key(b'F', ev, app_mode),
        Key::PageUp => tilde_key(5, ev),
        Key::PageDown => tilde_key(6, ev),
        Key::Insert => tilde_key(2, ev),
        Key::Delete => tilde_key(3, ev),
        Key::F(n) => function_key(n)?,
    };
    // Alt prefixes ESC, except for cursor and navigation keys that already carry the Alt bit in their xterm sequence.
    let carries_alt = matches!(
        ev.key,
        Key::Up
            | Key::Down
            | Key::Right
            | Key::Left
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Insert
            | Key::Delete
    ) && modifier_param(ev).is_some();
    if ev.alt && !carries_alt {
        let mut prefixed = vec![0x1b];
        prefixed.extend(body);
        Some(prefixed)
    } else {
        Some(body)
    }
}

/// Maps a browser `KeyboardEvent.key` value to a [`KeyEvent`]. `None` for keys the terminal does not take (modifiers
/// alone, unknown names). Printable text arrives as a single character.
#[must_use]
pub fn key_from_dom(name: &str, ctrl: bool, alt: bool, shift: bool) -> Option<KeyEvent> {
    let key = match name {
        "Enter" => Key::Enter,
        "Tab" => Key::Tab,
        "Backspace" => Key::Backspace,
        "Escape" => Key::Escape,
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "ArrowRight" => Key::Right,
        "ArrowLeft" => Key::Left,
        "Home" => Key::Home,
        "End" => Key::End,
        "PageUp" => Key::PageUp,
        "PageDown" => Key::PageDown,
        "Insert" => Key::Insert,
        "Delete" => Key::Delete,
        _ => {
            if let Some(n) = name.strip_prefix('F').and_then(|d| d.parse::<u8>().ok()) {
                Key::F(n)
            } else {
                let mut chars = name.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => Key::Char(c),
                    _ => return None,
                }
            }
        }
    };
    Some(KeyEvent { key, ctrl, alt, shift })
}

/// Result of a paste: the bytes to send and whether the text was cut at the limit (the UI shows a notice then).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paste {
    /// Bytes to send, at most [`MAX_PASTE_BYTES`] including any bracketed-paste markers.
    pub bytes: Vec<u8>,
    /// Whether the text was cut to fit the limit.
    pub truncated: bool,
}

/// Turns pasted text into the bytes to send.
///
/// ESC bytes are removed from the text first, so a paste cannot send an end-of-paste marker and leave bracketed mode.
/// When `bracketed` is set (the mirror reports bracketed paste mode) the text is wrapped in the paste markers. The
/// whole payload is cut to [`MAX_PASTE_BYTES`] at a character boundary.
#[must_use]
pub fn paste_bytes(text: &str, bracketed: bool) -> Paste {
    let clean: String = text.chars().filter(|&c| c != '\u{1b}').collect();
    let wrapper = if bracketed { PASTE_START.len() + PASTE_END.len() } else { 0 };
    let budget = MAX_PASTE_BYTES - wrapper;
    let mut cut = clean.len().min(budget);
    while !clean.is_char_boundary(cut) {
        cut -= 1;
    }
    let truncated = cut < clean.len();
    let mut bytes = Vec::with_capacity(cut + wrapper);
    if bracketed {
        bytes.extend_from_slice(PASTE_START);
    }
    bytes.extend_from_slice(&clean.as_bytes()[..cut]);
    if bracketed {
        bytes.extend_from_slice(PASTE_END);
    }
    Paste { bytes, truncated }
}

/// IME composition state of the input line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Composition {
    /// Whether a composition is open (between `compositionstart` and `compositionend`).
    pub composing: bool,
    /// The text of the open composition, shown to the user but not sent.
    pub text: String,
}

/// IME events of the browser, reduced to the three that matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImeEvent {
    /// `compositionstart`.
    Start,
    /// `compositionupdate` with the current candidate text.
    Update(String),
    /// `compositionend` with the committed text.
    End(String),
}

/// Reduces one IME event. The committed text is returned on `End` only, so nothing is sent during a composition.
#[must_use]
pub fn ime_reduce(state: &mut Composition, event: ImeEvent) -> Option<String> {
    match event {
        ImeEvent::Start => {
            state.composing = true;
            state.text.clear();
            None
        }
        ImeEvent::Update(text) => {
            state.text = text;
            None
        }
        ImeEvent::End(committed) => {
            state.composing = false;
            state.text.clear();
            (!committed.is_empty()).then_some(committed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(ev: KeyEvent, app: bool) -> Vec<u8> {
        key_to_bytes(&ev, app).expect("key sends bytes")
    }

    #[test]
    fn arrow_up_normal_and_application_mode() {
        assert_eq!(bytes(KeyEvent::plain(Key::Up), false), b"\x1b[A".to_vec());
        assert_eq!(bytes(KeyEvent::plain(Key::Up), true), b"\x1bOA".to_vec());
    }

    #[test]
    fn ctrl_c_is_etx_and_ctrl_shift_p_is_reserved() {
        let ctrl_c = KeyEvent { key: Key::Char('c'), ctrl: true, alt: false, shift: false };
        assert_eq!(bytes(ctrl_c, false), vec![0x03]);
        let chord = KeyEvent { key: Key::Char('P'), ctrl: true, alt: false, shift: true };
        assert_eq!(key_to_bytes(&chord, false), None);
    }

    #[test]
    fn paste_over_the_limit_is_cut_and_flagged() {
        let text = "a".repeat(MAX_PASTE_BYTES + 10);
        let paste = paste_bytes(&text, false);
        assert_eq!(paste.bytes.len(), MAX_PASTE_BYTES);
        assert!(paste.truncated);
    }

    #[test]
    fn paste_strips_escape_bytes_so_it_cannot_end_bracketed_mode() {
        let paste = paste_bytes("x\u{1b}[201~y", true);
        let inner = &paste.bytes[PASTE_START.len()..paste.bytes.len() - PASTE_END.len()];
        assert!(!inner.contains(&0x1b));
    }

    #[test]
    fn ime_sends_only_on_composition_end() {
        let mut state = Composition::default();
        assert_eq!(ime_reduce(&mut state, ImeEvent::Start), None);
        assert_eq!(ime_reduce(&mut state, ImeEvent::Update("ni".into())), None);
        assert_eq!(ime_reduce(&mut state, ImeEvent::End("你".into())), Some("你".to_owned()));
        assert!(!state.composing);
    }
}
