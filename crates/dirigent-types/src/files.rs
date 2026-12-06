//! Wire types of the files service (P2): workspace paths, file identity and kind, directory entries and the
//! files settings. Paths are always relative to a project root and `/`-separated.

use serde::{Deserialize, Serialize};

/// Why a [`WorkspacePath`] was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// The path is empty.
    #[error("path is empty")]
    Empty,
    /// The path starts with `/`.
    #[error("path is absolute")]
    Absolute,
    /// The path starts with a Windows drive prefix such as `C:`.
    #[error("path has a drive prefix")]
    DrivePrefix,
    /// A component is `.` or `..`.
    #[error("path has a . or .. component")]
    DotComponent,
    /// A component is empty (`a//b`) or the path ends with `/`.
    #[error("path has an empty component")]
    EmptyComponent,
    /// The path contains a backslash.
    #[error("path contains a backslash")]
    Backslash,
    /// The path contains a NUL byte.
    #[error("path contains a NUL byte")]
    Nul,
}

/// Path relative to the workspace root, always `/`-separated, never absolute, never containing `.` or `..`.
/// Deserialising validates the string; [`WorkspacePath::new`] is the only other way to build one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct WorkspacePath(pub String);

impl WorkspacePath {
    /// Validates `s` and wraps it.
    ///
    /// # Errors
    ///
    /// Returns [`PathError`] for an empty string, a NUL byte, a backslash, a leading `/`, a drive prefix such as
    /// `C:`, an empty component, or a `.` or `..` component.
    pub fn new(s: &str) -> Result<Self, PathError> {
        if s.is_empty() {
            return Err(PathError::Empty);
        }
        if s.contains('\0') {
            return Err(PathError::Nul);
        }
        if s.contains('\\') {
            return Err(PathError::Backslash);
        }
        if s.starts_with('/') {
            return Err(PathError::Absolute);
        }
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return Err(PathError::DrivePrefix);
        }
        for component in s.split('/') {
            match component {
                "" => return Err(PathError::EmptyComponent),
                "." | ".." => return Err(PathError::DotComponent),
                _ => {}
            }
        }
        Ok(Self(s.to_owned()))
    }

    /// The path as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WorkspacePath {
    type Error = PathError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(&value)
    }
}

impl From<WorkspacePath> for String {
    fn from(path: WorkspacePath) -> Self {
        path.0
    }
}

/// Identity of a file on disk at one moment. Save rejects a write whose expected version differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileVersion {
    /// Size in bytes.
    pub size: u64,
    /// Modification time, milliseconds since the Unix epoch.
    pub modified_ms: i64,
    /// SHA-256 of the content, lowercase hex.
    pub sha256_hex: String,
}

/// How the browser should treat a file. Decided by the server from the extension and a magic-byte sniff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    /// Plain text, opened in the editor.
    Text,
    /// Markdown, rendered as a sanitised preview.
    Markdown,
    /// A raster image from the allowlist.
    Image,
    /// A PDF document.
    Pdf,
    /// An Office document, converted by the operator's converter when one is set.
    Office,
    /// Any other binary content; download only.
    Binary,
    /// Text larger than the open limit; download only.
    TooLarge,
}

/// One entry of a directory listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    /// File or directory name without its parents.
    pub name: String,
    /// Path relative to the project root.
    pub path: WorkspacePath,
    /// `true` for a directory.
    pub is_dir: bool,
    /// Size in bytes; `0` for directories.
    pub size: u64,
    /// Kind of the file; directories are `Text`.
    pub kind: FileKind,
    /// `true` when `.gitignore` or a hidden-file rule matches the entry.
    pub ignored: bool,
}

/// The files settings section (`Settings.files`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FilesSettings {
    /// Absolute path of the Office converter binary; `None` disables the Office preview. Default `None`.
    pub office_converter: Option<String>,
}
