//! Adopting skill files that already exist on disk: the index records them, nothing is moved or copied.
//!
//! The files are hashed in place. An adopted entry has no `created_dirs`, so removing it deletes only the listed
//! files, and never a directory that was there before adoption.

use std::fs;
use std::path::Path;

use super::install::{MAX_FILE_BYTES, MAX_PACK_FILES};
use super::manifest::{check_name, sha256_hex};
use super::{Index, IndexEntry, IndexFile, PackError, pack_key};

/// Registers the files `rel_paths` (relative to `home`) of an existing skill as the pack `agent/name`.
///
/// Returns the recorded entry. Files are read with a size limit, hashed, and left where they are.
///
/// # Errors
///
/// [`PackError::Conflict`] when the key is already indexed, [`PackError::TooManyFiles`] over the file limit,
/// [`PackError::TooLargeFile`] for an oversized file, [`PackError::MissingFile`] for a path that does not exist,
/// [`PackError::PathEscapes`] for a path outside `home`.
pub fn adopt(
    home: &Path,
    agent: &str,
    name: &str,
    version: &str,
    rel_paths: &[String],
) -> Result<IndexEntry, PackError> {
    check_name("agent", agent)?;
    check_name("name", name)?;
    if rel_paths.len() > MAX_PACK_FILES {
        return Err(PackError::TooManyFiles);
    }
    let key = pack_key(agent, name);
    let mut index = Index::load(home)?;
    if index.packs.contains_key(&key) {
        return Err(PackError::Conflict { path: key });
    }
    let home_root = home.canonicalize()?;

    let mut files = Vec::with_capacity(rel_paths.len());
    for rel in rel_paths {
        let path = home_root.join(rel);
        let resolved = path.canonicalize().map_err(|_| PackError::MissingFile { path: rel.clone() })?;
        if !resolved.starts_with(&home_root) {
            return Err(PackError::PathEscapes { path: rel.clone() });
        }
        if !resolved.is_file() {
            return Err(PackError::MissingFile { path: rel.clone() });
        }
        let bytes = read_bounded(&resolved, rel)?;
        files.push(IndexFile { path: rel.clone(), sha256: sha256_hex(&bytes) });
    }

    let entry =
        IndexEntry { version: version.to_owned(), agent: agent.to_owned(), files, created_dirs: Vec::new() };
    index.packs.insert(key, entry.clone());
    index.save(home)?;
    Ok(entry)
}

/// Reads a file, refusing one larger than [`MAX_FILE_BYTES`].
fn read_bounded(path: &Path, rel: &str) -> Result<Vec<u8>, PackError> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err(PackError::TooLargeFile { path: rel.to_owned() });
    }
    Ok(buf)
}

/// Re-verifies an adopted or installed pack's recorded hashes against the files now on disk.
///
/// # Errors
///
/// [`PackError::HashMismatch`] naming the first file that changed, [`PackError::MissingFile`] for a removed one.
pub fn check_recorded(home: &Path, entry: &IndexEntry) -> Result<(), PackError> {
    for file in &entry.files {
        let bytes = read_bounded(&home.join(&file.path), &file.path)?;
        if sha256_hex(&bytes) != file.sha256 {
            return Err(PackError::HashMismatch { path: file.path.clone() });
        }
    }
    Ok(())
}
