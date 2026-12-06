//! Skill packs (P4 PB18): manifest parsing, pack verification and the install index.
//!
//! A pack is a directory holding a `pack.toml` manifest and the files it lists. Packs are untrusted
//! input: every path is checked before any pack file is read, and every digest is recomputed before a
//! pack counts as intact.

mod index;
mod manifest;

pub use index::{INDEX_FILE, Index, IndexEntry, IndexFile, index_path};
pub use manifest::{MANIFEST_FILE, MAX_MANIFEST_BYTES, PackManifest};

/// Errors from loading, verifying and indexing skill packs.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    /// The manifest is larger than 64 KiB; it is refused before it is parsed.
    #[error("manifest is larger than 64 KiB")]
    TooLarge,
    /// The manifest is not valid TOML, or it has a field the format does not define.
    #[error("invalid manifest: {0}")]
    Parse(String),
    /// A manifest field has a value outside the accepted form.
    #[error("invalid field `{field}`: {reason}")]
    InvalidField {
        /// The manifest field that failed.
        field: &'static str,
        /// Why the value was refused.
        reason: String,
    },
    /// A file entry is absolute, contains `..`, or resolves outside the pack directory.
    #[error("file `{path}` escapes the pack directory")]
    PathEscapes {
        /// The manifest path that was refused.
        path: String,
    },
    /// A listed file does not exist or is not a regular file.
    #[error("file `{path}` is missing or not a regular file")]
    MissingFile {
        /// The manifest path that is missing.
        path: String,
    },
    /// A file's SHA-256 digest differs from the manifest.
    #[error("file `{path}` does not match its manifest hash")]
    HashMismatch {
        /// The manifest path whose digest differs.
        path: String,
    },
    /// The index file exists but is not a valid index.
    #[error("invalid index: {0}")]
    InvalidIndex(String),
    /// A filesystem operation failed.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}
