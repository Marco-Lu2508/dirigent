//! Installing a verified pack into an agent's skill root.
//!
//! Every file is read once, hashed, and the bytes that were hashed are the bytes written, so a file changed on
//! disk after verification cannot slip through. Writes use `create_new`, so an existing file is never overwritten.
//! If anything fails after the first write, everything the install created is removed again.

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use super::manifest::{MANIFEST_FILE, PackManifest, sha256_hex};
use super::{Index, IndexEntry, PackError, pack_key};

/// Largest single file accepted from a pack, in bytes.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Largest number of files a pack may list.
pub const MAX_PACK_FILES: usize = 256;
/// Largest total size of a pack's files, in bytes.
pub const MAX_PACK_BYTES: u64 = 16 * 1024 * 1024;

/// Installs the pack in `pack_dir` under `skill_root` for the agent named in its manifest.
///
/// `home` is `DIRIGENT_HOME`; `skill_root` must lie inside it. Returns the index entry that was recorded.
///
/// # Errors
///
/// [`PackError::Conflict`] when the pack is already installed or a destination exists,
/// [`PackError::SymlinkRefused`] for a symlink on the destination path, [`PackError::TooLargeFile`],
/// [`PackError::TooManyFiles`] or [`PackError::PackTooLarge`] for limits, and the verification errors of
/// [`PackManifest::load`]. On any error nothing is left behind.
pub fn install(home: &Path, skill_root: &Path, pack_dir: &Path) -> Result<IndexEntry, PackError> {
    let pack = PackManifest::load(pack_dir)?;
    let agent = pack.manifest.agent.clone();
    install_loaded(home, &agent, skill_root, &pack)
}

/// Installs a pack for the named target `agent`, which decides the index key and the recorded agent. A pack written for
/// one agent installs only for that agent; a pack written for `any` installs for every agent, once per agent.
///
/// # Errors
///
/// [`PackError::Conflict`] when the pack is already installed for that agent, plus every error of [`install`].
pub fn install_for(
    home: &Path,
    agent: &str,
    skill_root: &Path,
    pack_dir: &Path,
) -> Result<IndexEntry, PackError> {
    super::manifest::check_name("agent", agent)?;
    let pack = PackManifest::load(pack_dir)?;
    if pack.manifest.agent != ANY_AGENT && pack.manifest.agent != agent {
        return Err(PackError::Conflict { path: format!("{}:{}", pack.manifest.agent, pack.manifest.name) });
    }
    install_loaded(home, agent, skill_root, &pack)
}

/// The manifest `agent` value of a pack that may be installed for any agent.
pub const ANY_AGENT: &str = "any";

fn install_loaded(
    home: &Path,
    agent: &str,
    skill_root: &Path,
    pack: &PackManifest,
) -> Result<IndexEntry, PackError> {
    let files = &pack.manifest.files;
    if files.len() > MAX_PACK_FILES {
        return Err(PackError::TooManyFiles);
    }
    let key = pack_key(agent, &pack.manifest.name);
    let mut index = Index::load(home)?;
    if index.packs.contains_key(&key) {
        return Err(PackError::Conflict { path: key });
    }

    let home_root = home.canonicalize()?;
    ensure_inside(&home_root, skill_root)?;

    // Read and hash every file first. The bytes hashed here are the bytes written below.
    let mut staged: Vec<(String, Vec<u8>)> = Vec::with_capacity(files.len());
    let mut total: u64 = 0;
    for file in files {
        let src = pack.resolve(&file.path)?;
        let bytes = read_bounded(&src, &file.path)?;
        total += bytes.len() as u64;
        if total > MAX_PACK_BYTES {
            return Err(PackError::PackTooLarge);
        }
        if sha256_hex(&bytes) != file.sha256 {
            return Err(PackError::HashMismatch { path: file.path.clone() });
        }
        staged.push((file.path.clone(), bytes));
    }

    let mut ledger = Ledger::default();
    let result = write_all(&home_root, skill_root, &staged, &mut ledger);
    if let Err(e) = result {
        ledger.rollback();
        return Err(e);
    }

    // Index paths are relative to DIRIGENT_HOME, the same base adopt and remove use.
    let mut entry = IndexEntry::from_manifest(&pack.manifest);
    agent.clone_into(&mut entry.agent);
    for (file, indexed) in files.iter().zip(entry.files.iter_mut()) {
        indexed.path = relative(&home_root, &skill_root.join(&file.path));
    }
    entry.created_dirs = ledger.dirs.iter().map(|d| relative(&home_root, d)).collect();
    index.packs.insert(key, entry.clone());
    if let Err(e) = index.save(home) {
        ledger.rollback();
        return Err(e);
    }
    Ok(entry)
}

/// Reads a pack file, refusing a file larger than [`MAX_FILE_BYTES`] without reading past the limit.
fn read_bounded(path: &Path, rel: &str) -> Result<Vec<u8>, PackError> {
    let file = fs::File::open(path)?;
    let mut buf = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err(PackError::TooLargeFile { path: rel.to_owned() });
    }
    Ok(buf)
}

/// Writes every staged file, creating parent directories and recording what was created.
fn write_all(
    home_root: &Path,
    skill_root: &Path,
    staged: &[(String, Vec<u8>)],
    ledger: &mut Ledger,
) -> Result<(), PackError> {
    ensure_dir(home_root, skill_root, ledger)?;
    for (rel, bytes) in staged {
        check_components(rel)?;
        let dest = skill_root.join(rel);
        let parent = dest.parent().unwrap_or(skill_root);
        ensure_dir(home_root, parent, ledger)?;
        if fs::symlink_metadata(&dest).is_ok() {
            return Err(PackError::Conflict { path: rel.clone() });
        }
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&dest).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                PackError::Conflict { path: rel.clone() }
            } else {
                PackError::Io(e)
            }
        })?;
        ledger.files.push(dest.clone());
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    Ok(())
}

/// Creates `dir` and its missing ancestors up to `home_root`, refusing any symlink on the way.
fn ensure_dir(home_root: &Path, dir: &Path, ledger: &mut Ledger) -> Result<(), PackError> {
    let rel = dir
        .strip_prefix(home_root)
        .map_err(|_| PackError::SymlinkRefused { path: dir.display().to_string() })?;
    let mut current = home_root.to_path_buf();
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return Err(PackError::SymlinkRefused { path: dir.display().to_string() });
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(PackError::SymlinkRefused { path: current.display().to_string() });
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(PackError::Conflict { path: current.display().to_string() }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current)?;
                ledger.dirs.push(current.clone());
            }
            Err(e) => return Err(PackError::Io(e)),
        }
    }
    Ok(())
}

/// Refuses a skill root that is not inside `home_root`, or whose existing part contains a symlink.
fn ensure_inside(home_root: &Path, skill_root: &Path) -> Result<(), PackError> {
    if !skill_root.starts_with(home_root) {
        return Err(PackError::SymlinkRefused { path: skill_root.display().to_string() });
    }
    let mut current = PathBuf::new();
    for component in skill_root.components() {
        current.push(component);
        if let Ok(meta) = fs::symlink_metadata(&current)
            && meta.file_type().is_symlink()
        {
            return Err(PackError::SymlinkRefused { path: current.display().to_string() });
        }
    }
    Ok(())
}

/// Rejects a manifest path that would not stay a plain relative path below the skill root.
fn check_components(rel: &str) -> Result<(), PackError> {
    if Path::new(rel).components().all(|c| matches!(c, Component::Normal(_))) && rel != MANIFEST_FILE {
        Ok(())
    } else {
        Err(PackError::PathEscapes { path: rel.to_owned() })
    }
}

/// Path relative to `home_root`, with `/` separators, for the index.
fn relative(home_root: &Path, path: &Path) -> String {
    path.strip_prefix(home_root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// Everything one install created, so a failed install can be undone exactly.
#[derive(Default)]
struct Ledger {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Ledger {
    /// Removes the created files, then the created directories that are now empty, deepest first.
    fn rollback(&self) {
        for file in self.files.iter().rev() {
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}
