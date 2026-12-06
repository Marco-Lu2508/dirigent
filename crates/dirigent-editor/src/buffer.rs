//! Rope buffer: text, line terminator and BOM state, mutations with revision tracking.

use std::ops::Range;

use ropey::Rope;

use crate::edit::{self, EditCommand};
use crate::error::EditorError;
use crate::lines::{self, Position};
use dirigent_types::editor::{EditorSnapshot, LineEnding};
use dirigent_types::files::FileVersion;

const BOM: char = '\u{feff}';

/// Lines changed by one successful mutation, as zero-based line indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    /// Changed line indices (half-open).
    pub lines: Range<u32>,
}

/// An open text document: a rope plus the file's BOM and line-ending state.
#[derive(Debug, Clone)]
pub struct Buffer {
    rope: Rope,
    bom: bool,
    line_ending: LineEnding,
    revision: u64,
    saved_revision: u64,
}

/// Returns `Crlf` when the first line break is `\r\n`, else `Lf`.
fn detect_line_ending(text: &str) -> LineEnding {
    let first_break = text.find(lines::is_line_break);
    match first_break {
        Some(i) if text[i..].starts_with("\r\n") => LineEnding::Crlf,
        _ => LineEnding::Lf,
    }
}

/// Smallest line range covering both inputs.
pub(crate) fn union_lines(a: Range<u32>, b: Range<u32>) -> Range<u32> {
    a.start.min(b.start)..a.end.max(b.end)
}

impl Buffer {
    /// Builds a buffer from file text. A leading BOM is removed and recorded; the rest is stored verbatim.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let (bom, body) = match text.strip_prefix(BOM) {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        Self {
            rope: Rope::from_str(body),
            bom,
            line_ending: detect_line_ending(body),
            revision: 0,
            saved_revision: 0,
        }
    }

    /// Number of lines, counted as `ropey` does (a trailing line break yields an empty last line).
    #[must_use]
    pub fn len_lines(&self) -> u32 {
        u32::try_from(self.rope.len_lines()).unwrap_or(u32::MAX)
    }

    /// Text of line `idx` without its terminator, or `None` if the line does not exist.
    #[must_use]
    pub fn line(&self, idx: u32) -> Option<String> {
        lines::line_text(&self.rope, usize::try_from(idx).ok()?)
    }

    /// Rope content without the BOM.
    #[must_use]
    pub fn to_text_body(&self) -> String {
        self.rope.to_string()
    }

    /// Full file text: the body with the BOM prepended when the file had one.
    #[must_use]
    pub fn to_file_text(&self) -> String {
        if self.bom { format!("{BOM}{}", self.rope) } else { self.rope.to_string() }
    }

    /// Line terminator used for lines the editor inserts.
    #[must_use]
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Whether the file had a leading BOM.
    #[must_use]
    pub fn bom(&self) -> bool {
        self.bom
    }

    /// Number of successful mutations since creation.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// True when the buffer changed since the last `mark_saved()` (or since creation).
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    /// Records the current revision as the saved state.
    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
    }

    /// Inserts `text` at `at`. The text is stored verbatim. Same as `apply(EditCommand::Insert { .. })`.
    ///
    /// # Errors
    ///
    /// Returns `EditorError::OutOfRange` if `at` is outside the buffer; the buffer is then unchanged.
    pub fn insert(&mut self, at: Position, text: &str) -> Result<Changed, EditorError> {
        self.apply(EditCommand::Insert { at, text: text.to_owned() })
    }

    /// Deletes the text between `range.start` and `range.end` (exclusive). Same as `apply(EditCommand::Delete { .. })`.
    ///
    /// # Errors
    ///
    /// Returns `EditorError::OutOfRange` if either end is outside the buffer or `start` is after `end`;
    /// the buffer is then unchanged.
    pub fn delete(&mut self, range: Range<Position>) -> Result<Changed, EditorError> {
        self.apply(EditCommand::Delete { range })
    }

    /// Applies one edit command. A successful command bumps the revision exactly once; a failed one leaves the buffer unchanged.
    ///
    /// # Errors
    ///
    /// Returns `EditorError::OutOfRange` if a position of `cmd` is outside the buffer or a range is reversed.
    pub fn apply(&mut self, cmd: EditCommand) -> Result<Changed, EditorError> {
        self.apply_with_inverse(cmd).map(|(changed, _)| changed)
    }

    /// Applies `cmd` and returns the commands that revert it, in the order they must be applied.
    /// Used by `History`; the revision is bumped once.
    pub(crate) fn apply_with_inverse(
        &mut self,
        cmd: EditCommand,
    ) -> Result<(Changed, Vec<EditCommand>), EditorError> {
        let (changed_lines, undo) = match cmd {
            EditCommand::Insert { at, text } => {
                let changed_lines = self.raw_insert(at, &text)?;
                (changed_lines, vec![EditCommand::Delete { range: at..edit::end_of(at, &text) }])
            }
            EditCommand::Delete { range } => {
                let (changed_lines, removed) = self.raw_remove(&range)?;
                (changed_lines, vec![EditCommand::Insert { at: range.start, text: removed }])
            }
            EditCommand::Replace { range, text } => {
                // `raw_remove` validates the range first; `range.start` stays valid after the removal,
                // so the insert below cannot fail.
                let (removed_lines, removed) = self.raw_remove(&range)?;
                let inserted_lines = self.raw_insert(range.start, &text)?;
                let undo = vec![
                    EditCommand::Delete { range: range.start..edit::end_of(range.start, &text) },
                    EditCommand::Insert { at: range.start, text: removed },
                ];
                (union_lines(removed_lines, inserted_lines), undo)
            }
        };
        self.revision += 1;
        Ok((Changed { lines: changed_lines }, undo))
    }

    /// Inserts without bumping the revision. Returns the changed lines.
    fn raw_insert(&mut self, at: Position, text: &str) -> Result<Range<u32>, EditorError> {
        let idx = lines::char_index(&self.rope, at)?;
        self.rope.insert(idx, text);
        // The inserted text spans this many extra lines as ropey counts line breaks.
        let breaks = u32::try_from(Rope::from_str(text).len_lines().saturating_sub(1)).unwrap_or(u32::MAX);
        Ok(at.line..at.line.saturating_add(breaks).saturating_add(1))
    }

    /// Removes without bumping the revision. Returns the changed lines and the removed text.
    fn raw_remove(&mut self, range: &Range<Position>) -> Result<(Range<u32>, String), EditorError> {
        let start = lines::char_index(&self.rope, range.start)?;
        let end = lines::char_index(&self.rope, range.end)?;
        if start > end {
            return Err(EditorError::OutOfRange { pos: range.end });
        }
        let removed = self.rope.slice(start..end).to_string();
        self.rope.remove(start..end);
        Ok((range.start.line..range.end.line.saturating_add(1), removed))
    }

    /// Snapshot for the protocol: line count, file version, line ending and BOM.
    #[must_use]
    pub fn snapshot(&self, version: FileVersion) -> EditorSnapshot {
        EditorSnapshot { text_lines: self.len_lines(), version, line_ending: self.line_ending, bom: self.bom }
    }
}
