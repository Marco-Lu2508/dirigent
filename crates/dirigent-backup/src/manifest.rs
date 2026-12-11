//! The manifest inside every backup archive: what the archive holds, when it was taken, the schema version of the
//! database snapshot, and the size plus SHA-256 of every file entry. Restore refuses an archive whose entries do
//! not match its manifest — a backup without a manifest (the legacy `settings.json`/`projects.json`/`tasks.json`
//! container) is refused with a reason instead of being half-applied.

use dirigent_types::platform::BackupScope;
use serde::{Deserialize, Serialize};

/// Entry name of the manifest inside the archive.
pub const MANIFEST_FILE: &str = "manifest.json";
/// Entry name of the consistent SQLite snapshot inside the archive; also the database file name in the data root.
pub const DATABASE_FILE: &str = "dirigent.sqlite3";
/// Value of [`Manifest::format`].
pub const MANIFEST_FORMAT: &str = "dirigent-backup";
/// Version of the manifest structure. A reader refuses every other value.
pub const MANIFEST_VERSION: u32 = 1;

/// One file entry of the archive, as the manifest records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestFile {
    /// Entry name inside the archive.
    pub name: String,
    /// Size of the entry in bytes.
    pub bytes: u64,
    /// Lowercase hex SHA-256 of the entry bytes.
    pub sha256: String,
}

/// The backup manifest: the second entry of every archive, next to the database snapshot it describes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`MANIFEST_FORMAT`] for archives this build writes and accepts.
    pub format: String,
    /// Always [`MANIFEST_VERSION`] for archives this build writes and accepts.
    pub manifest_version: u32,
    /// Creation time as milliseconds since the Unix epoch.
    pub created_unix_ms: u64,
    /// Schema version recorded inside the database snapshot.
    pub schema_version: i64,
    /// The scopes the backup was taken for. All scopes live in the database snapshot.
    pub scopes: Vec<BackupScope>,
    /// Every file entry of the archive with size and SHA-256. Exactly the database snapshot.
    pub files: Vec<ManifestFile>,
}

impl Manifest {
    /// The manifest entry describing the database snapshot, when the manifest lists one.
    #[must_use]
    pub fn database_entry(&self) -> Option<&ManifestFile> {
        self.files.iter().find(|file| file.name == DATABASE_FILE)
    }
}
