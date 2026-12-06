//! Line model: positions, line terminators and conversions between `Position` and rope indices.

use ropey::Rope;

use crate::error::EditorError;

/// A zero-based position. `line` is the line index; `col` counts chars within the line (terminator excluded).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position {
    /// Zero-based line index.
    pub line: u32,
    /// Zero-based char index within the line.
    pub col: u32,
}

/// Line terminator the editor uses for lines it inserts. Mirrors `LineEnding` of P2-editor-2 section 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// `\n`.
    Lf,
    /// `\r\n`.
    Crlf,
}

/// Characters that ropey counts as line breaks.
#[must_use]
pub fn is_line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// Removes one trailing line terminator: `\r\n`, or a single line-break char.
#[must_use]
pub fn strip_terminator(line: &str) -> &str {
    if let Some(stripped) = line.strip_suffix("\r\n") {
        return stripped;
    }
    match line.chars().next_back() {
        Some(c) if is_line_break(c) => &line[..line.len() - c.len_utf8()],
        _ => line,
    }
}

/// Text of line `idx` without its terminator, or `None` if the line does not exist.
#[must_use]
pub fn line_text(rope: &Rope, idx: usize) -> Option<String> {
    if idx >= rope.len_lines() {
        return None;
    }
    let full: String = rope.line(idx).chunks().collect();
    Some(strip_terminator(&full).to_owned())
}

/// Converts `pos` to a char index of `rope`. A column may range from 0 to the line's content length.
///
/// # Errors
///
/// Returns `EditorError::OutOfRange` if the line does not exist or the column is past the line's content.
pub fn char_index(rope: &Rope, pos: Position) -> Result<usize, EditorError> {
    let out = EditorError::OutOfRange { pos };
    let line = usize::try_from(pos.line).map_err(|_| out)?;
    let col = usize::try_from(pos.col).map_err(|_| out)?;
    let text = line_text(rope, line).ok_or(out)?;
    if col > text.chars().count() {
        return Err(out);
    }
    Ok(rope.line_to_char(line) + col)
}
