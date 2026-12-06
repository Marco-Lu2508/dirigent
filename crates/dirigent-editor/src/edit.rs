//! Edit commands: the data form of every change to a buffer.

use std::ops::Range;

use ropey::Rope;

use crate::lines::Position;

/// A mutation of a buffer. `Buffer::apply` executes one; `History` records them for undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditCommand {
    /// Inserts `text` at `at`, verbatim.
    Insert {
        /// Insertion point.
        at: Position,
        /// Text to insert.
        text: String,
    },
    /// Removes the text between `range.start` and `range.end` (end exclusive).
    Delete {
        /// Span to remove.
        range: Range<Position>,
    },
    /// Replaces the text between `range.start` and `range.end` (end exclusive) with `text`.
    Replace {
        /// Span to replace.
        range: Range<Position>,
        /// Replacement text, stored verbatim.
        text: String,
    },
}

/// Position directly after `text` once it has been inserted at `at`.
#[must_use]
pub fn end_of(at: Position, text: &str) -> Position {
    let rope = Rope::from_str(text);
    let last_line = rope.len_lines().saturating_sub(1);
    if last_line == 0 {
        let chars = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        return Position { line: at.line, col: at.col.saturating_add(chars) };
    }
    let line_offset = u32::try_from(last_line).unwrap_or(u32::MAX);
    let col = u32::try_from(rope.line(last_line).len_chars()).unwrap_or(u32::MAX);
    Position { line: at.line.saturating_add(line_offset), col }
}
