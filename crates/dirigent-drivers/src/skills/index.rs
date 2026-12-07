//! The skill index: `DIRIGENT_HOME/skills/index.json`, the record of installed packs.
//!
//! The index is the only source for removal: a pack's removal deletes exactly the files it lists here.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use dirigent_types::SkillPackManifest;
use serde::{Deserialize, Serialize};

use super::PackError;

/// File name of the index under `DIRIGENT_HOME/skills/`.
pub const INDEX_FILE: &str = "index.json";

/// One file written by an installed pack, with the digest it had when written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexFile {
    /// Path of the file relative to `DIRIGENT_HOME`.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 digest of the file.
    pub sha256: String,
}

/// One installed pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexEntry {
    /// Pack version, as the author wrote it.
    pub version: String,
    /// The agent the pack is installed for.
    pub agent: String,
    /// Every file the pack wrote, in manifest order. Paths are relative to `DIRIGENT_HOME`.
    pub files: Vec<IndexFile>,
    /// Directories the install created, relative to `DIRIGENT_HOME`, parents first. Removal deletes them only if empty.
    #[serde(default)]
    pub created_dirs: Vec<String>,
}

impl IndexEntry {
    /// Builds the index entry for an installed pack from its manifest.
    #[must_use]
    pub fn from_manifest(manifest: &SkillPackManifest) -> Self {
        Self {
            version: manifest.version.clone(),
            agent: manifest.agent.clone(),
            files: manifest
                .files
                .iter()
                .map(|f| IndexFile { path: f.path.clone(), sha256: f.sha256.clone() })
                .collect(),
            created_dirs: Vec::new(),
        }
    }
}

/// The index of installed packs, keyed by pack name. The ordered map keeps the file byte-stable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    /// Installed packs by name.
    pub packs: BTreeMap<String, IndexEntry>,
}

/// Path of the index file for the given `DIRIGENT_HOME` directory.
#[must_use]
pub fn index_path(home: &Path) -> PathBuf {
    home.join("skills").join(INDEX_FILE)
}

impl Index {
    /// Loads the index from `home`. A missing index is an empty one.
    ///
    /// # Errors
    ///
    /// Returns [`PackError::InvalidIndex`] when the file exists but does not parse, and
    /// [`PackError::Io`] when it cannot be read.
    pub fn load(home: &Path) -> Result<Self, PackError> {
        let path = index_path(home);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| PackError::InvalidIndex(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(PackError::Io(e)),
        }
    }

    /// Writes the index to `home` atomically: a temporary file in the same directory, synced, then renamed
    /// over the index. A reader sees either the old index or the new one, never a partial file.
    ///
    /// # Errors
    ///
    /// Returns [`PackError::Io`] when a file cannot be written, synced or renamed.
    pub fn save(&self, home: &Path) -> Result<(), PackError> {
        let path = index_path(home);
        let dir = path.parent().unwrap_or(home);
        fs::create_dir_all(dir)?;

        let mut bytes =
            serde_json::to_vec_pretty(self).map_err(|e| PackError::InvalidIndex(e.to_string()))?;
        bytes.push(b'\n');

        let tmp = dir.join(format!("{INDEX_FILE}.tmp-{}", std::process::id()));
        let written = (|| -> Result<(), std::io::Error> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, &path)
        })();
        if let Err(e) = written {
            // Best effort: the temporary file must not outlive a failed save.
            let _ = fs::remove_file(&tmp);
            return Err(PackError::Io(e));
        }
        Ok(())
    }
}
