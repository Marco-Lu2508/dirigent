//! Restore of a backup in three steps: `stage` authenticates the whole stream and parses it into memory, `plan`
//! describes what would change, and `restore` writes files only after the caller asks for it. Nothing reaches the
//! target before the age stream has verified to its last chunk.

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::SecretString;
use dirigent_types::platform::BackupScope;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::archive::scope_file;
use crate::{BackupError, crypto};

/// Size limits applied while staging. The archive is refused as soon as a limit is exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest single entry, in bytes.
    pub max_entry_bytes: u64,
    /// Largest sum of all entries, in bytes.
    pub max_total_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_entry_bytes: 64 << 20, max_total_bytes: 256 << 20 }
    }
}

/// A verified backup held in memory. Only `stage` creates one, and only after the stream has authenticated.
pub struct Staged {
    /// Identifier of the backup: lowercase hex SHA-256 over the entry names and contents.
    pub id: String,
    /// The entries in archive order: scope and contents.
    pub files: Vec<(BackupScope, Vec<u8>)>,
    /// Sum of the entry sizes in bytes.
    pub bytes: u64,
}

impl std::fmt::Debug for Staged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The contents are user data and are deliberately left out of debug output.
        f.debug_struct("Staged").field("id", &self.id).field("bytes", &self.bytes).finish_non_exhaustive()
    }
}

/// One file a restore would write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlannedFile {
    /// File name inside the data root.
    pub name: String,
    /// Size of the restored content in bytes.
    pub bytes: u64,
    /// `true` when a file of that name already exists in the target.
    pub exists: bool,
}

/// A top-level settings key whose value would change.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SettingChange {
    /// The top-level key.
    pub key: String,
    /// The value in the target now, `None` when the key is absent.
    pub current: Option<serde_json::Value>,
    /// The value the backup holds, `None` when the backup drops the key.
    pub restored: Option<serde_json::Value>,
}

/// What a restore would do. Shown to the user before the restore is confirmed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    /// Identifier of the backup the plan was made from.
    pub id: String,
    /// The scopes the backup holds.
    pub scopes: Vec<BackupScope>,
    /// Sum of the restored sizes in bytes.
    pub bytes: u64,
    /// The files a restore would write.
    pub files: Vec<PlannedFile>,
    /// The settings keys that would change.
    pub settings_diff: Vec<SettingChange>,
}

/// The files a restore wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// Paths written, in write order.
    pub written: Vec<PathBuf>,
}

/// Maps an entry name of the archive to its scope. Only the three known file names are accepted; any other name,
/// including one with a directory part, a `..` or an absolute path, yields `None`.
fn scope_of(name: &str) -> Option<BackupScope> {
    [BackupScope::Settings, BackupScope::Projects, BackupScope::Tasks]
        .into_iter()
        .find(|scope| scope_file(*scope) == name)
}

/// Authenticates and parses a backup. Every byte of the stream is read and verified before this returns, so a
/// truncated or tampered file fails here and leaves nothing behind.
///
/// # Errors
///
/// [`BackupError::BadHeader`] for a file that is not a backup of this version, [`BackupError::Decrypt`] for a wrong
/// passphrase or any authentication or stream failure, [`BackupError::UnsafeEntry`] for an entry that is not a
/// regular file of the known set, [`BackupError::TooLarge`] when a limit is exceeded, and [`BackupError::Format`]
/// for a duplicated entry.
pub fn stage<R: BufRead>(
    mut input: R,
    passphrase: &SecretString,
    limits: Limits,
) -> Result<Staged, BackupError> {
    crypto::check_prefix(&mut input)?;
    let decrypted = crypto::decrypt_stream(passphrase, input)?;
    let mut archive = tar::Archive::new(decrypted);
    let mut files: Vec<(BackupScope, Vec<u8>)> = Vec::new();
    let mut total = 0u64;
    let entries = archive.entries().map_err(|_| BackupError::Decrypt)?;
    for entry in entries {
        let mut entry = entry.map_err(|_| BackupError::Decrypt)?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let scope = scope_of(&name).ok_or_else(|| BackupError::UnsafeEntry(name.clone()))?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            return Err(BackupError::UnsafeEntry(name));
        }
        if files.iter().any(|(s, _)| *s == scope) {
            return Err(BackupError::Format(format!("duplicate entry {name}")));
        }
        let declared = entry.header().size().map_err(|_| BackupError::Format(name.clone()))?;
        if declared > limits.max_entry_bytes {
            return Err(BackupError::TooLarge(name));
        }
        let mut bytes = Vec::new();
        (&mut entry)
            .take(limits.max_entry_bytes + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| BackupError::Decrypt)?;
        if bytes.len() as u64 > limits.max_entry_bytes {
            return Err(BackupError::TooLarge(name));
        }
        total += bytes.len() as u64;
        if total > limits.max_total_bytes {
            return Err(BackupError::TooLarge("archive total".to_owned()));
        }
        files.push((scope, bytes));
    }
    // The tar reader stops at the end-of-archive blocks; the last age chunk (and its tag) may still be unread.
    // Drain the rest so the whole stream is authenticated before anything is returned.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(|_| BackupError::Decrypt)?;
    let id = staged_id(&files);
    let bytes = total;
    Ok(Staged { id, files, bytes })
}

/// Computes the backup identifier from the entry names and contents.
fn staged_id(files: &[(BackupScope, Vec<u8>)]) -> String {
    let mut hasher = Sha256::new();
    for (scope, bytes) in files {
        hasher.update(scope_file(*scope).as_bytes());
        hasher.update([0u8]);
        hasher.update(bytes);
    }
    crypto::hex(&hasher.finalize())
}

/// Describes the restore of `staged` into `root`: the files, whether they exist, and the settings keys that change.
///
/// # Errors
///
/// [`BackupError::Format`] if the restored settings or the current settings file is not a JSON object,
/// [`BackupError::Io`] if an existing file cannot be read.
pub fn plan(staged: &Staged, root: &Path) -> Result<Plan, BackupError> {
    let mut files = Vec::new();
    let mut scopes = Vec::new();
    for (scope, bytes) in &staged.files {
        let name = scope_file(*scope);
        let exists = fs::symlink_metadata(root.join(name)).is_ok();
        files.push(PlannedFile { name: name.to_owned(), bytes: bytes.len() as u64, exists });
        scopes.push(*scope);
    }
    let settings_diff = settings_diff(staged, root)?;
    Ok(Plan { id: staged.id.clone(), scopes, bytes: staged.bytes, files, settings_diff })
}

/// Compares the restored settings document with the one in `root`, key by key.
fn settings_diff(staged: &Staged, root: &Path) -> Result<Vec<SettingChange>, BackupError> {
    let Some((_, restored_bytes)) = staged.files.iter().find(|(s, _)| *s == BackupScope::Settings) else {
        return Ok(Vec::new());
    };
    let restored = parse_object(restored_bytes)?;
    let current = match fs::read(root.join(scope_file(BackupScope::Settings))) {
        Ok(bytes) => parse_object(&bytes)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => serde_json::Map::new(),
        Err(err) => return Err(BackupError::Io(err)),
    };
    let mut keys: Vec<&String> = current.keys().chain(restored.keys()).collect();
    keys.sort();
    keys.dedup();
    Ok(keys
        .into_iter()
        .filter(|key| current.get(*key) != restored.get(*key))
        .map(|key| SettingChange {
            key: key.clone(),
            current: current.get(key).cloned(),
            restored: restored.get(key).cloned(),
        })
        .collect())
}

/// Writes the staged files into `root`. Nothing is written unless `confirm` is `true`; with `confirm` false the
/// function returns an empty outcome and leaves `root` untouched (dry run, decision D8).
///
/// All targets are checked before the first write: an existing file (or a symlink at the target) stops the restore
/// unless `overwrite` is set. Each file is written to a temporary name in `root` and renamed into place.
///
/// # Errors
///
/// [`BackupError::Overwrite`] when a target exists and `overwrite` is false, [`BackupError::Io`] for a failed write
/// or a `root` that does not exist.
pub fn restore(
    staged: &Staged,
    root: &Path,
    confirm: bool,
    overwrite: bool,
) -> Result<RestoreOutcome, BackupError> {
    if !confirm {
        return Ok(RestoreOutcome { written: Vec::new() });
    }
    let root = fs::canonicalize(root)?;
    let targets: Vec<(PathBuf, &[u8])> =
        staged.files.iter().map(|(scope, bytes)| (root.join(scope_file(*scope)), bytes.as_slice())).collect();
    if !overwrite {
        for (target, _) in &targets {
            if fs::symlink_metadata(target).is_ok() {
                return Err(BackupError::Overwrite(target.display().to_string()));
            }
        }
    }
    let mut written = Vec::new();
    for (target, bytes) in targets {
        let tmp = target.with_extension("restore-tmp");
        {
            let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        fs::rename(&tmp, &target)?;
        written.push(target);
    }
    Ok(RestoreOutcome { written })
}

/// Parses a settings document that must be a JSON object.
fn parse_object(bytes: &[u8]) -> Result<serde_json::Map<String, serde_json::Value>, BackupError> {
    match serde_json::from_slice(bytes) {
        Ok(serde_json::Value::Object(map)) => Ok(map),
        _ => Err(BackupError::Format("settings is not a JSON object".to_owned())),
    }
}
