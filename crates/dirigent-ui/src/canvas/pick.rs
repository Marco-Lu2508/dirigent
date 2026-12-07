//! Pure choices of the canvas pane (UIW1): which board to show, where a new note lands, what a note may contain, and how a
//! board id becomes a URL segment. Native-tested in `tests/canvas_load.rs`.

use dirigent_types::BoardId;

/// Longest note, in bytes: the server refuses a `ref_id` outside 1 to 128 bytes.
pub const MAX_NOTE_BYTES: usize = 128;

/// Name given to a board the user creates from the pane.
pub const DEFAULT_BOARD_NAME: &str = "Board";

/// Grid pitch of the notes the pane places, in board units.
const SLOT_PITCH: u32 = 32;

/// Notes per row of the placement grid.
const SLOTS_PER_ROW: u32 = 8;

/// The board to show: `current` when the list still holds it, else the first board of the list. `None` for an empty list.
#[must_use]
pub fn pick_board(boards: &[BoardId], current: Option<&BoardId>) -> Option<BoardId> {
    if let Some(board) = current.filter(|board| boards.contains(board)) {
        return Some(board.clone());
    }
    boards.first().cloned()
}

/// The text of a note: trimmed, and refused when empty or longer than [`MAX_NOTE_BYTES`] bytes.
#[must_use]
pub fn note_text(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_NOTE_BYTES {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// The top-left corner of the note number `count` (0-based) on the board: notes fill rows of eight, 32 units apart.
#[must_use]
pub fn next_position(count: usize) -> (f64, f64) {
    let slot = u32::try_from(count).unwrap_or(0);
    (f64::from((slot % SLOTS_PER_ROW) * SLOT_PITCH), f64::from((slot / SLOTS_PER_ROW) * SLOT_PITCH))
}

/// Upper-case hex digits of a percent escape.
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encodes a value for one URL path segment. Unreserved characters (letters, digits, `-`, `_`, `.`, `~`) pass
/// through; every other byte becomes `%XX`.
#[must_use]
pub fn encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0F)]));
        }
    }
    out
}
