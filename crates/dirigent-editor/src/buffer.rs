//! Rope buffer: text, line terminator and BOM state, mutations with revision tracking.

use std::ops::Range;

use ropey::Rope;

use crate::error::EditorError;
use crate::lines::{self, LineEnding, Position};

const BOM: char = '\u{feff}';

/// Lines changed by one successful mutation, as zero-based line indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changed {
    /// Changed line indices (half-open).
    pub lines: Range<u32>,
}

/// Version of a file on disk. Placeholder mirroring ED2 (P2-editor-2 section 2); reconcile with `dirigent-types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileVersion {
    /// Size in bytes.
    pub size: u64,
    /// Modification time in milliseconds since the Unix epoch.
    pub modified_ms: i64,
    /// SHA-256 over the file bytes, lowercase hex.
    pub sha256_hex: String,
}

/// Snapshot of an open buffer. Placeholder mirroring ED2 (P2-editor-2 section 2); reconcile with `dirigent-types`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSnapshot {
    /// Number of lines, as the rope counts them.
    pub text_lines: u32,
    /// Version of the file the buffer was read from.
    pub version: FileVersion,
    /// Terminator used for inserted lines.
    pub line_ending: LineEnding,
    /// Whether the file starts with a byte order mark.
    pub bom: bool,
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

    /// Inserts `text` at `at`. The text is stored verbatim.
    ///
    /// # Errors
    ///
    /// Returns `EditorError::OutOfRange` if `at` is outside the buffer; the buffer is then unchanged.
    pub fn insert(&mut self, at: Position, text: &str) -> Result<Changed, EditorError> {
        let idx = lines::char_index(&self.rope, at)?;
        self.rope.insert(idx, text);
        // Line breaks in `text` as ropey counts them; the inserted text spans this many extra lines.
        let breaks = u32::try_from(Rope::from_str(text).len_lines() - 1).unwrap_or(u32::MAX);
        Ok(self.bump(at.line..at.line.saturating_add(breaks).saturating_add(1)))
    }

    /// Deletes the text between `range.start` and `range.end` (exclusive).
    ///
    /// # Errors
    ///
    /// Returns `EditorError::OutOfRange` if either end is outside the buffer or `start` is after `end`;
    /// the buffer is then unchanged.
    pub fn delete(&mut self, range: Range<Position>) -> Result<Changed, EditorError> {
        let start = lines::char_index(&self.rope, range.start)?;
        let end = lines::char_index(&self.rope, range.end)?;
        if start > end {
            return Err(EditorError::OutOfRange { pos: range.end });
        }
        self.rope.remove(start..end);
        Ok(self.bump(range.start.line..range.end.line.saturating_add(1)))
    }

    fn bump(&mut self, lines: Range<u32>) -> Changed {
        self.revision += 1;
        Changed { lines }
    }

    /// Snapshot for the protocol: line count, file version, line ending and BOM.
    #[must_use]
    pub fn snapshot(&self, version: FileVersion) -> EditorSnapshot {
        EditorSnapshot { text_lines: self.len_lines(), version, line_ending: self.line_ending, bom: self.bom }
    }
}
