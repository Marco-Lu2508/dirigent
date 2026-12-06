//! Request and response bodies of the files service (P2). Every `root` is a project identifier; the server validates
//! it (non-empty, at most 64 bytes) and resolves it to a canonical directory. `path` is relative to that root.

use dirigent_types::{
    DirEntry, EditorSnapshot, FileKind, FileVersion, HighlightSpan, LineEnding, WorkspacePath,
};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::FILES_LIST`]. An empty `path` lists the root itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListRequest {
    /// Project identifier.
    pub root: String,
    /// Directory relative to the root; empty for the root.
    pub path: String,
}

/// Response of [`crate::routes::FILES_LIST`]: sorted directories first, then names, case-insensitive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesListResponse {
    /// The entries of the directory.
    pub entries: Vec<DirEntry>,
}

/// Body of the routes that act on one file: [`crate::routes::FILES_STAT`], [`crate::routes::FILES_OPEN`],
/// [`crate::routes::FILES_MARKDOWN`] and [`crate::routes::FILES_OFFICE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesPathRequest {
    /// Project identifier.
    pub root: String,
    /// File relative to the root.
    pub path: WorkspacePath,
}

/// Response of [`crate::routes::FILES_OPEN`]: the snapshot and the body, which is at most 10 MiB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesOpenResponse {
    /// Metadata of the file.
    pub snapshot: EditorSnapshot,
    /// The text body, without a byte order mark.
    pub text: String,
}

/// Body of [`crate::routes::FILES_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesSaveRequest {
    /// Project identifier.
    pub root: String,
    /// File relative to the root.
    pub path: WorkspacePath,
    /// The new text of the buffer.
    pub text: String,
    /// The version the client read; the save is refused when the file on disk differs.
    pub expected: FileVersion,
    /// Line terminator to write.
    pub line_ending: LineEnding,
    /// Write even when `expected` differs (used after the user picks "overwrite"). Default `false`.
    #[serde(default)]
    pub overwrite: bool,
}

/// Response of [`crate::routes::FILES_SAVE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesSaveResponse {
    /// Version of the file after the write.
    pub version: FileVersion,
}

/// Body of [`crate::routes::FILES_HIGHLIGHT`]: the lines `from_line..to_line` (end exclusive) of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesHighlightRequest {
    /// Project identifier.
    pub root: String,
    /// File relative to the root.
    pub path: WorkspacePath,
    /// First line, zero-based.
    pub from_line: u32,
    /// Line after the last one, zero-based.
    pub to_line: u32,
}

/// Response of [`crate::routes::FILES_HIGHLIGHT`]. Named apart from the code-block `HighlightResponse` of the
/// `HIGHLIGHT` route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesHighlightResponse {
    /// Spans of the requested lines.
    pub spans: Vec<HighlightSpan>,
}

/// Response of [`crate::routes::FILES_MARKDOWN`]. The HTML has passed the sanitiser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkdownPreview {
    /// Sanitised HTML.
    pub html: String,
}

/// Response of [`crate::routes::FILES_OFFICE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfficePreview {
    /// Kind of the file.
    pub kind: FileKind,
    /// Converted HTML or plain text; empty when there is no converter.
    pub html_or_text: String,
    /// Empty on success; otherwise explains why there is no preview (for example no converter is configured).
    pub note: String,
}
