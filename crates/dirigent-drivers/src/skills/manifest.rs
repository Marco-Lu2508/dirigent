//! The `pack.toml` manifest: strict parsing, path confinement and digest verification.

use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use dirigent_types::{PackFile, SkillPackManifest};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::PackError;

/// File name of the manifest inside a pack directory.
pub const MANIFEST_FILE: &str = "pack.toml";

/// Largest manifest accepted, in bytes. A bigger file is refused before it is parsed.
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;

/// Longest pack or agent name accepted.
const MAX_NAME_LEN: usize = 64;

/// Wire form of the manifest. Unknown fields are refused, not ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    name: String,
    version: String,
    agent: String,
    files: Vec<RawFile>,
}

/// Wire form of one file entry.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    path: String,
    sha256: String,
}

/// A validated pack manifest bound to its pack directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackManifest {
    /// The manifest values, as the pack author wrote them.
    pub manifest: SkillPackManifest,
    /// The canonical pack directory the manifest was loaded from.
    pub root: PathBuf,
}

impl PackManifest {
    /// Loads and validates `dir/pack.toml`.
    ///
    /// Only the manifest is read here. Every listed path is checked lexically first, then resolved
    /// through symlinks and required to stay inside the pack directory. No pack file content is read.
    ///
    /// # Errors
    ///
    /// Returns [`PackError::TooLarge`], [`PackError::Parse`], [`PackError::InvalidField`],
    /// [`PackError::PathEscapes`] or [`PackError::MissingFile`] for a manifest that is not acceptable.
    pub fn load(dir: &Path) -> Result<Self, PackError> {
        let text = read_manifest_text(&dir.join(MANIFEST_FILE))?;
        let raw: RawManifest = toml::from_str(&text).map_err(|e| PackError::Parse(e.to_string()))?;

        check_name("name", &raw.name)?;
        check_name("agent", &raw.agent)?;
        semver::Version::parse(&raw.version)
            .map_err(|e| PackError::InvalidField { field: "version", reason: e.to_string() })?;

        let root = dir.canonicalize()?;
        let mut files: Vec<PackFile> = Vec::with_capacity(raw.files.len());
        for entry in raw.files {
            check_relative(&entry.path)?;
            check_digest(&entry.sha256)?;
            if files.iter().any(|f| f.path == entry.path) {
                return Err(PackError::InvalidField {
                    field: "files",
                    reason: format!("duplicate path `{}`", entry.path),
                });
            }
            confine(&root, &entry.path)?;
            files.push(PackFile { path: entry.path, sha256: entry.sha256 });
        }

        Ok(Self {
            manifest: SkillPackManifest { name: raw.name, version: raw.version, agent: raw.agent, files },
            root,
        })
    }

    /// Loads the pack in `dir` and recomputes the SHA-256 of every listed file.
    ///
    /// # Errors
    ///
    /// Returns every error of [`PackManifest::load`], plus [`PackError::HashMismatch`] naming the first
    /// file whose digest differs from the manifest.
    pub fn verify(dir: &Path) -> Result<Self, PackError> {
        let pack = Self::load(dir)?;
        for file in &pack.manifest.files {
            let path = pack.resolve(&file.path)?;
            let bytes = fs::read(&path)?;
            if sha256_hex(&bytes) != file.sha256 {
                return Err(PackError::HashMismatch { path: file.path.clone() });
            }
        }
        Ok(pack)
    }

    /// Resolves a listed path to its canonical location, rechecking confinement at call time.
    ///
    /// # Errors
    ///
    /// Returns [`PackError::PathEscapes`] when the resolved file leaves the pack directory, and
    /// [`PackError::MissingFile`] when it does not exist.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, PackError> {
        confine(&self.root, rel)
    }
}

/// Reads the manifest, refusing a file larger than [`MAX_MANIFEST_BYTES`] before parsing it.
fn read_manifest_text(path: &Path) -> Result<String, PackError> {
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(MAX_MANIFEST_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(PackError::TooLarge);
    }
    String::from_utf8(buf).map_err(|e| PackError::Parse(e.to_string()))
}

/// Accepts a pack or agent name: 1 to 64 characters of `a-z`, `0-9`, `-` and `_`, starting with a letter or digit.
pub(super) fn check_name(field: &'static str, value: &str) -> Result<(), PackError> {
    let first_ok = value.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    let rest_ok = value.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if first_ok && rest_ok && value.len() <= MAX_NAME_LEN {
        Ok(())
    } else {
        Err(PackError::InvalidField {
            field,
            reason: "use 1-64 characters from a-z, 0-9, '-' and '_', starting with a letter or digit".into(),
        })
    }
}

/// Checks that a manifest path is a plain relative path: no root, prefix or `..` component.
pub(super) fn check_relative(path: &str) -> Result<(), PackError> {
    let parsed = Path::new(path);
    if path.is_empty() || path.contains('\\') {
        return Err(PackError::InvalidField { field: "files", reason: format!("malformed path `{path}`") });
    }
    for component in parsed.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {
                return Err(PackError::InvalidField {
                    field: "files",
                    reason: format!("path `{path}` must not start with `.`"),
                });
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(PackError::PathEscapes { path: path.to_owned() });
            }
        }
    }
    Ok(())
}

/// Checks that a digest is 64 lowercase hexadecimal characters.
fn check_digest(value: &str) -> Result<(), PackError> {
    if value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        Ok(())
    } else {
        Err(PackError::InvalidField {
            field: "sha256",
            reason: "expected 64 lowercase hexadecimal characters".into(),
        })
    }
}

/// Resolves `root/rel` through symlinks and requires the result to be a regular file inside `root`.
fn confine(root: &Path, rel: &str) -> Result<PathBuf, PackError> {
    let joined = root.join(rel);
    let resolved = joined.canonicalize().map_err(|_| PackError::MissingFile { path: rel.to_owned() })?;
    if !resolved.starts_with(root) {
        return Err(PackError::PathEscapes { path: rel.to_owned() });
    }
    if !resolved.is_file() {
        return Err(PackError::MissingFile { path: rel.to_owned() });
    }
    Ok(resolved)
}

/// Lowercase hexadecimal SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in &digest {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}
