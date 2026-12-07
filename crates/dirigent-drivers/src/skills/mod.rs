//! Skill packs (P4 PB18): manifest parsing, pack verification and the install index.
//!
//! A pack is a directory holding a `pack.toml` manifest and the files it lists. Packs are untrusted
//! input: every path is checked before any pack file is read, and every digest is recomputed before a
//! pack counts as intact.

mod adopt;
mod backup;
mod index;
mod install;
mod manifest;
mod remove;

pub use adopt::{adopt, check_recorded};
pub use backup::{backup, restore_archive};
pub use index::{INDEX_FILE, Index, IndexEntry, IndexFile, index_path};
pub use install::{ANY_AGENT, MAX_FILE_BYTES, MAX_PACK_BYTES, MAX_PACK_FILES, install, install_for};
pub use manifest::{MANIFEST_FILE, MAX_MANIFEST_BYTES, PackManifest, sha256_hex};
pub use remove::remove;

/// Index key of an installed pack: `agent:name`. Names never contain `:`, so the key is one URL path segment and the
/// same pack can be installed for two agents and removed for one of them.
#[must_use]
pub fn pack_key(agent: &str, name: &str) -> String {
    format!("{agent}:{name}")
}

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
    /// A destination path already exists and is not recorded in the index; nothing is written.
    #[error("destination `{path}` already exists and is not owned by a pack")]
    Conflict {
        /// The path that already exists.
        path: String,
    },
    /// A destination component, or the skill root itself, is a symbolic link.
    #[error("refusing to write through symbolic link at `{path}`")]
    SymlinkRefused {
        /// The path whose component is a link.
        path: String,
    },
    /// A pack file is larger than [`MAX_FILE_BYTES`].
    #[error("file `{path}` is larger than the per-file limit")]
    TooLargeFile {
        /// The manifest path of the oversized file.
        path: String,
    },
    /// A pack lists more than [`MAX_PACK_FILES`] files.
    #[error("pack lists more files than the limit")]
    TooManyFiles,
    /// The pack's files together are larger than [`MAX_PACK_BYTES`].
    #[error("pack is larger than the total size limit")]
    PackTooLarge,
    /// No installed pack has this key.
    #[error("no installed pack `{key}`")]
    NotInstalled {
        /// The index key that was looked up.
        key: String,
    },
    /// A tar archive is malformed or contains an entry outside the restore root.
    #[error("unsafe or malformed archive: {0}")]
    BadArchive(String),
}
