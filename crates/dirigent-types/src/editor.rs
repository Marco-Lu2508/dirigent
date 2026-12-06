//! Wire types of the code editor (P2): the snapshot returned on open and the highlight spans of a line range.
//! Highlight classes are backend-neutral: the highlighter is syntect (P2 decision D2), but the vocabulary does not
//! name it.

use serde::{Deserialize, Serialize};

use crate::files::FileVersion;

/// Line terminator the editor writes for lines it inserts, and restores on save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    /// `\n`.
    Lf,
    /// `\r\n`.
    Crlf,
}

/// Metadata of an opened text file, sent with its body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorSnapshot {
    /// Number of lines, as the rope counts them (a trailing newline gives an empty last line).
    pub text_lines: u32,
    /// Version of the file on disk when it was read; the expected version of the next save.
    pub version: FileVersion,
    /// Line terminator of the file.
    pub line_ending: LineEnding,
    /// `true` when the file starts with a byte order mark.
    pub bom: bool,
}

/// A coloured run of characters on one line. Columns are chars, `end_col` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightSpan {
    /// Zero-based line index.
    pub line: u32,
    /// First char column of the run.
    pub start_col: u32,
    /// Column after the last char of the run.
    pub end_col: u32,
    /// Colour class of the run.
    pub class: HighlightClass,
}

/// Colour class of a highlight span. The browser maps each class to a CSS class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightClass {
    /// Language keyword.
    Keyword,
    /// String literal.
    String,
    /// Comment.
    Comment,
    /// Numeric literal.
    Number,
    /// Type name.
    Type,
    /// Function or method name.
    Function,
    /// Punctuation or operator.
    Punct,
    /// Anything else.
    Plain,
}
