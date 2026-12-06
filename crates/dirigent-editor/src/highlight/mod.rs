//! Syntax highlighting (P2 ED4). The backend is syntect (P2 decision D2: tree-sitter does not link for wasm32).
//!
//! Spans are produced in chunks of at most [`MAX_LINES_PER_CALL`] lines. [`HighlightCache`] keeps parser
//! checkpoints so that repeated calls on one document re-parse only from the first changed line.

mod classes;
mod syntect;

use std::ops::Range;

use dirigent_types::editor::HighlightSpan;
use dirigent_types::files::WorkspacePath;

use crate::buffer::Buffer;

pub use self::syntect::{
    CHECKPOINT_INTERVAL, HighlightCache, HighlightStats, MAX_LINES_PER_CALL, syntax_set_loads,
};

/// Languages the highlighter knows. `Plain` and `Markdown` differ only in what they colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// Rust source.
    Rust,
    /// TypeScript source. Highlighted with syntect's bundled JavaScript grammar, so type annotations get no
    /// `Type` spans (known gap, see the module docs of `highlight::syntect`).
    TypeScript,
    /// Markdown text.
    Markdown,
    /// Anything without highlighting; always yields no spans.
    Plain,
}

impl Language {
    /// Detects the language from the extension of a workspace path. The match is case-insensitive.
    #[must_use]
    pub fn from_path(path: &WorkspacePath) -> Self {
        let name = path.as_str().rsplit('/').next().unwrap_or("");
        let Some((_, ext)) = name.rsplit_once('.') else {
            return Self::Plain;
        };
        match ext.to_ascii_lowercase().as_str() {
            "rs" => Self::Rust,
            "ts" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "md" | "markdown" => Self::Markdown,
            _ => Self::Plain,
        }
    }

    /// Extension syntect uses to find the syntax, `None` for `Plain`.
    fn syntax_extension(self) -> Option<&'static str> {
        match self {
            Self::Rust => Some("rs"),
            // syntect 5.3.0 ships no TypeScript grammar; the JavaScript one is the closest bundled syntax.
            Self::TypeScript => Some("js"),
            Self::Markdown => Some("md"),
            Self::Plain => None,
        }
    }
}

/// Highlight spans for `lines` of `buf`, using a fresh cache (a full parse from line 0).
///
/// Returns at most [`MAX_LINES_PER_CALL`] lines of spans; callers loop over larger ranges, or keep a
/// [`HighlightCache`] between calls.
#[must_use]
pub fn highlight_lines(buf: &Buffer, lang: Language, lines: Range<u32>) -> Vec<HighlightSpan> {
    HighlightCache::new().highlight(buf, lang, lines)
}
