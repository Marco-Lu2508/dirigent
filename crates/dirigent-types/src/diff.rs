//! Wire types of text diffs: files, hunks, lines, and the byte spans of word-level highlights.
//!
//! The server computes these from git output; the engine in `dirigent-diff` builds the same shapes. A `FileDiff`
//! is always complete for the lines it carries: a file cut by the caps sets `truncated` instead of dropping lines
//! silently.

use serde::{Deserialize, Serialize};

/// Serde helper: leaves `no_newline` out of the wire form when it is `false`. Serde requires the reference form.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// The role of one line inside a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    /// Present in both versions, shown for orientation.
    Context,
    /// Only in the new version.
    Added,
    /// Only in the old version.
    Removed,
}

/// One line of a hunk. `text` has no `\n`; a trailing `\r` is kept so a CRLF file round-trips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// Whether the line is context, added or removed.
    pub kind: LineKind,
    /// 1-based line number in the old version; `None` for added lines.
    pub old_no: Option<u32>,
    /// 1-based line number in the new version; `None` for removed lines.
    pub new_no: Option<u32>,
    /// The line's content without its line terminator.
    pub text: String,
    /// True when git marked the line as missing its final newline (`\ No newline at end of file`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub no_newline: bool,
}

/// One hunk of a file diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// Index of the hunk within its file, starting at 0; hunk requests refer to hunks by this id.
    pub id: u32,
    /// First line of the hunk in the old version (1-based).
    pub old_start: u32,
    /// Number of old-version lines the hunk covers.
    pub old_lines: u32,
    /// First line of the hunk in the new version (1-based).
    pub new_start: u32,
    /// Number of new-version lines the hunk covers.
    pub new_lines: u32,
    /// Text after the second `@@` of the hunk header (usually the enclosing function), may be empty.
    pub heading: String,
    /// The lines of the hunk, in order.
    pub lines: Vec<DiffLine>,
}

/// How a path changed between the two sides of a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    /// The path did not exist on the old side.
    Added,
    /// The content changed.
    Modified,
    /// The path does not exist on the new side.
    Deleted,
    /// The content moved to a new path, see `FileDiff.old_path`.
    Renamed,
    /// The content was copied from another path, see `FileDiff.old_path`.
    Copied,
    /// The file kind changed, for example a file became a symbolic link.
    TypeChanged,
}

/// The full diff of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    /// Path on the new side (the only path for non-renames).
    pub path: String,
    /// Path on the old side, set for renames and copies.
    pub old_path: Option<String>,
    /// How the file changed.
    pub status: FileStatus,
    /// True for binary files; `hunks` is then empty.
    pub binary: bool,
    /// True for submodule entries; `hunks` is then empty.
    pub submodule: bool,
    /// Mode of the old side, for example `100644`, when it changed or the file was deleted.
    pub old_mode: Option<String>,
    /// Mode of the new side, when it changed or the file was added.
    pub new_mode: Option<String>,
    /// Similarity in percent for renames and copies.
    pub similarity: Option<u8>,
    /// Number of added lines in all hunks.
    pub additions: u32,
    /// Number of removed lines in all hunks.
    pub deletions: u32,
    /// The hunks, in file order.
    pub hunks: Vec<Hunk>,
    /// True when the 50,000-line or 8 MiB cap cut the file.
    pub truncated: bool,
    /// Lower-case hex SHA-256 of the raw git output of this file; the server computes it, clients treat it as opaque.
    pub token: String,
}

/// One row of a file list: enough to show the list without loading any hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFileEntry {
    /// Path on the new side.
    pub path: String,
    /// Path on the old side, set for renames and copies.
    pub old_path: Option<String>,
    /// How the file changed.
    pub status: FileStatus,
    /// True for binary files.
    pub binary: bool,
    /// Number of added lines.
    pub additions: u32,
    /// Number of removed lines.
    pub deletions: u32,
}

/// A list of changed files with totals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffFiles {
    /// The changed files, in git's order; at most 20,000 entries.
    pub files: Vec<DiffFileEntry>,
    /// True when the entry cap cut the list.
    pub truncated: bool,
    /// Sum of `additions` over all files.
    pub total_additions: u32,
    /// Sum of `deletions` over all files.
    pub total_deletions: u32,
}

/// A byte range inside one line's `text`. Both offsets fall on char boundaries; `end` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// Byte offset of the first byte of the range.
    pub start: u32,
    /// Byte offset just after the last byte of the range.
    pub end: u32,
}
