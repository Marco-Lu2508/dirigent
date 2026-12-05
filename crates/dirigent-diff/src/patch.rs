//! Unified patch parser and hunk patch builder.
//!
//! [`parse_patch`] reads the output of `git diff --no-color --no-ext-diff --no-textconv -M` (run with
//! `core.quotePath=false`) into [`FileDiff`] values. [`hunk_patch`] writes a patch that `git apply --cached
//! --recount` accepts for a chosen subset of one file's hunks. Neither function spawns processes.

mod build;
mod header;
mod parse;
mod paths;

use dirigent_types::diff::FileDiff;

/// Caps applied while parsing a patch. Exceeding them truncates the result instead of failing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PatchLimits {
    /// Files beyond this count are dropped and [`ParsedPatch::truncated`] is set.
    pub max_files: usize,
    /// Hunk lines beyond this total end the current file (its `truncated` flag is set) and stop the parse.
    pub max_lines: usize,
}

/// The files of a parsed patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPatch {
    /// The parsed files, in patch order.
    pub files: Vec<FileDiff>,
    /// True when a file or line cap cut the patch.
    pub truncated: bool,
}

/// Errors of [`parse_patch`] and [`hunk_patch`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatchError {
    /// A header or hunk line could not be read; `line` is 1-based within the patch.
    #[error("malformed patch at line {line}")]
    Malformed {
        /// 1-based line number of the offending line.
        line: usize,
    },
    /// The requested hunk id does not exist in the file.
    #[error("no hunk with id {0}")]
    UnknownHunk(u32),
    /// The file is binary or a submodule, so it has no text hunks to stage.
    #[error("file has no text hunks")]
    NotText,
    /// Reserved for a file that cannot be reproduced exactly; this crate does not return it yet.
    #[error("patch cannot be reproduced exactly")]
    Lossy,
}

/// Parses git's unified diff output into files, honouring `limits`.
///
/// Never panics on any input: malformed input returns [`PatchError::Malformed`].
pub fn parse_patch(patch: &str, limits: &PatchLimits) -> Result<ParsedPatch, PatchError> {
    parse::parse(patch, limits)
}

/// Builds a patch with the file header and only the hunks named by `hunk_ids`.
///
/// Ids are emitted in ascending order and duplicates are ignored. Hunk counts are recomputed from the lines.
pub fn hunk_patch(file: &FileDiff, hunk_ids: &[u32]) -> Result<String, PatchError> {
    build::hunk_patch(file, hunk_ids)
}
