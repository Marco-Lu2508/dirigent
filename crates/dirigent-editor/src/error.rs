//! Errors of the editor core.

use crate::lines::Position;

/// Errors returned by buffer operations. A failed operation leaves the buffer unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EditorError {
    /// The position lies outside the buffer: the line does not exist, or the column is past the line's content.
    #[error("position {}:{} is out of range", .pos.line, .pos.col)]
    OutOfRange {
        /// The offending position.
        pos: Position,
    },
}
