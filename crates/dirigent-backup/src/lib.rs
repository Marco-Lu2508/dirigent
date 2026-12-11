//! Backup archives of Dirigent data (plan `docs/plans/P5-platform.md`, decision D7 and D8, task PFP3).
//!
//! A backup is a fixed container prefix (magic and version) followed by an `age` passphrase-encrypted stream of a
//! tar archive holding exactly two entries: a consistent SQLite snapshot of the real database
//! (`dirigent.sqlite3`, taken with `VACUUM INTO`) and `manifest.json` (schema version, creation timestamp, and
//! size plus SHA-256 of every entry). Writing streams through the encryptor; restore authenticates the whole
//! stream, verifies the manifest against the entries, snapshots the current database, verifies the staged
//! snapshot for real, and only then swaps it in — an empty or inconsistent backup is an error, never a success.

pub mod archive;
pub mod crypto;
pub mod manifest;
pub mod restore;

pub use archive::{seal, write_backup};
pub use manifest::{Manifest, ManifestFile};
pub use restore::{Limits, Plan, PlannedFile, RestoreOutcome, Staged, restore, stage};

/// Errors of the backup and restore services. No variant carries the passphrase or key material.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    /// The file is not a backup of this format or version.
    #[error("not a Dirigent backup of a supported version")]
    BadHeader,
    /// Authentication failed: a wrong passphrase, a damaged or truncated file.
    #[error("backup could not be decrypted (wrong passphrase or damaged file)")]
    Decrypt,
    /// Encryption could not be set up.
    #[error("backup could not be encrypted")]
    Encrypt,
    /// An archive entry is not a plain file in the known set, or would leave the target root.
    #[error("unsafe archive entry refused: {0}")]
    UnsafeEntry(String),
    /// An entry or the whole archive exceeds the configured size limit.
    #[error("archive entry exceeds the size limit: {0}")]
    TooLarge(String),
    /// The target already holds a file the restore would replace, and overwrite was not requested.
    #[error("restore would overwrite an existing file: {0}")]
    Overwrite(String),
    /// The decrypted archive is not a valid tar stream or a settings document is not valid JSON.
    #[error("backup content is malformed: {0}")]
    Format(String),
    /// A database snapshot could not be taken (backup, pre-restore). The operation aborted before writing
    /// anything it would have replaced.
    #[error("backup snapshot failed: {0}")]
    Snapshot(String),
    /// The manifest is missing, malformed, or disagrees with the archive entries (size, SHA-256, schema
    /// version). The restore aborted with nothing written.
    #[error("backup manifest verification failed: {0}")]
    Manifest(String),
    /// Reading or writing a file failed.
    #[error("backup I/O failed: {0}")]
    Io(#[from] std::io::Error),
}
