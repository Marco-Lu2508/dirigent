//! Skill pack manifests (P4 PB19). A pack is a named, versioned set of files for one agent. Each file is listed with its
//! SHA-256 digest, so an installed pack can be checked against its manifest.

use serde::{Deserialize, Serialize};

/// One file of a pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackFile {
    /// Path of the file relative to the pack root; never absolute and never containing `..`.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 digest of the file, 64 characters.
    pub sha256: String,
}

/// The manifest of a skill pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillPackManifest {
    /// Pack name.
    pub name: String,
    /// Pack version, as the author writes it.
    pub version: String,
    /// The agent the pack is for.
    pub agent: String,
    /// The files of the pack.
    pub files: Vec<PackFile>,
}
