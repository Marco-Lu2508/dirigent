//! Restore of a backup in three steps: `stage` authenticates the whole stream, parses it, and verifies the
//! manifest against every entry; `plan` describes what would change; `restore` replaces the database only after
//! the caller confirms, a pre-restore snapshot of the current database exists, and the staged snapshot passes a
//! real verification (integrity check, schema version, one read query) in a temporary file.
//!
//! Application boundary: the swap replaces `dirigent.sqlite3` by one atomic rename. A server process that is
//! already running keeps its open (now unlinked) database file and does not see the restored data — the server
//! must be stopped before the restore, or restarted right after it. The HTTP route says so in its response. The
//! stale `-wal`/`-shm` sidecars of the replaced database are removed before the rename; the pre-restore snapshot
//! (a consistent `VACUUM INTO` copy taken just before) always holds the previous state.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use age::secrecy::SecretString;
use dirigent_types::platform::BackupScope;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::manifest::{DATABASE_FILE, MANIFEST_FILE, MANIFEST_FORMAT, MANIFEST_VERSION, Manifest};
use crate::{BackupError, crypto};

/// Monotonic counter keeping simultaneous in-process restore temp names apart.
static RESTORE_COUNTER: AtomicU64 = AtomicU64::new(0);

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

/// A verified backup held in memory: manifest checked against every entry, database bytes authenticated by the
/// age stream. Only `stage` creates one from a file; `restore` re-verifies the manifest before writing anything.
pub struct Staged {
    /// Identifier of the backup: lowercase hex SHA-256 over the entry names and contents.
    pub id: String,
    /// The manifest carried by the archive, already verified against the database entry.
    pub manifest: Manifest,
    /// The database snapshot bytes (`dirigent.sqlite3` inside the archive).
    pub database: Vec<u8>,
    /// Size of the database snapshot in bytes.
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

/// What a restore would do. Shown to the user before the restore is confirmed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    /// Identifier of the backup the plan was made from.
    pub id: String,
    /// The scopes the backup holds.
    pub scopes: Vec<BackupScope>,
    /// Size of the restored database snapshot in bytes.
    pub bytes: u64,
    /// The files a restore would write.
    pub files: Vec<PlannedFile>,
    /// Schema version recorded in the restored database snapshot.
    pub schema_version: i64,
    /// Creation time of the backup as milliseconds since the Unix epoch.
    pub created_unix_ms: u64,
}

/// The outcome of an applied restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// Paths written, in write order.
    pub written: Vec<PathBuf>,
    /// The pre-restore snapshot of the previous database, when one existed and was replaced.
    pub pre_snapshot: Option<PathBuf>,
}

/// Verifies one staged database against its manifest: format and version, exactly the expected file list, and
/// size plus SHA-256 of the snapshot. Any mismatch is a [`BackupError::Manifest`] with the concrete reason.
fn verify_against_manifest(manifest: &Manifest, database: &[u8]) -> Result<(), BackupError> {
    if manifest.format != MANIFEST_FORMAT || manifest.manifest_version != MANIFEST_VERSION {
        return Err(BackupError::Manifest(format!(
            "unsupported manifest format {} version {}",
            manifest.format, manifest.manifest_version
        )));
    }
    if manifest.scopes.is_empty() {
        return Err(BackupError::Manifest("manifest lists no scopes".to_owned()));
    }
    if manifest.files.len() != 1 {
        return Err(BackupError::Manifest(format!(
            "manifest lists {} files; expected exactly the database snapshot",
            manifest.files.len()
        )));
    }
    let entry = manifest
        .database_entry()
        .ok_or_else(|| BackupError::Manifest(format!("manifest does not list {DATABASE_FILE}")))?;
    if entry.bytes != database.len() as u64 {
        return Err(BackupError::Manifest(format!(
            "size mismatch for {DATABASE_FILE}: manifest says {} bytes, archive holds {}",
            entry.bytes,
            database.len()
        )));
    }
    let actual = crypto::hex(&Sha256::digest(database));
    if entry.sha256 != actual {
        return Err(BackupError::Manifest(format!(
            "sha256 mismatch for {DATABASE_FILE}: manifest says {}, archive holds {actual}",
            entry.sha256
        )));
    }
    Ok(())
}

/// Authenticates and parses a backup. Every byte of the stream is read and verified before this returns, so a
/// truncated or tampered file fails here and leaves nothing behind. After decryption the manifest is parsed and
/// verified against the entries: a missing manifest, a missing database entry, or a size/hash mismatch aborts
/// with the concrete reason. Legacy archives holding `settings.json`/`projects.json`/`tasks.json` are refused as
/// unknown entries — those files were never the live data.
///
/// # Errors
///
/// [`BackupError::BadHeader`] for a file that is not a backup of this version, [`BackupError::Decrypt`] for a
/// wrong passphrase or any authentication failure, [`BackupError::UnsafeEntry`] for an entry outside the known
/// set, [`BackupError::TooLarge`] when a limit is exceeded, [`BackupError::Format`] for a duplicated entry, and
/// [`BackupError::Manifest`] when the manifest is missing or disagrees with the archive.
pub fn stage<R: BufRead>(
    mut input: R,
    passphrase: &SecretString,
    limits: Limits,
) -> Result<Staged, BackupError> {
    crypto::check_prefix(&mut input)?;
    let decrypted = crypto::decrypt_stream(passphrase, input)?;
    let mut archive = tar::Archive::new(decrypted);
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total = 0u64;
    let read_entries = archive.entries().map_err(|_| BackupError::Decrypt)?;
    for entry in read_entries {
        let mut entry = entry.map_err(|_| BackupError::Decrypt)?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        if name != MANIFEST_FILE && name != DATABASE_FILE {
            return Err(BackupError::UnsafeEntry(name));
        }
        if entry.header().entry_type() != tar::EntryType::Regular {
            return Err(BackupError::UnsafeEntry(name));
        }
        if entries.iter().any(|(existing, _)| *existing == name) {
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
        entries.push((name, bytes));
    }
    // The tar reader stops at the end-of-archive blocks; the last age chunk (and its tag) may still be unread.
    // Drain the rest so the whole stream is authenticated before anything is returned.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(|_| BackupError::Decrypt)?;

    let manifest_bytes = entries
        .iter()
        .find(|(name, _)| name == MANIFEST_FILE)
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or_else(|| {
            BackupError::Manifest(
                "backup contains no manifest.json; legacy backups without a manifest are refused".to_owned(),
            )
        })?;
    let manifest: Manifest = serde_json::from_slice(manifest_bytes).map_err(|err| {
        BackupError::Manifest(format!("manifest.json is not a valid Dirigent backup manifest: {err}"))
    })?;
    let database =
        entries.into_iter().find(|(name, _)| name == DATABASE_FILE).map(|(_, bytes)| bytes).ok_or_else(
            || BackupError::Manifest(format!("backup contains no {DATABASE_FILE} database snapshot")),
        )?;
    verify_against_manifest(&manifest, &database)?;
    let id = staged_id(&manifest, &database);
    Ok(Staged { id, bytes: database.len() as u64, database, manifest })
}

/// Computes the backup identifier from the manifest facts and the snapshot contents.
fn staged_id(manifest: &Manifest, database: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(DATABASE_FILE.as_bytes());
    hasher.update([0u8]);
    hasher.update(database);
    hasher.update(manifest.created_unix_ms.to_le_bytes());
    hasher.update(manifest.schema_version.to_le_bytes());
    crypto::hex(&hasher.finalize())
}

/// Describes the restore of `staged` into `root`: the database file it would write and whether one exists there.
#[must_use]
pub fn plan(staged: &Staged, root: &Path) -> Plan {
    let exists = fs::symlink_metadata(root.join(DATABASE_FILE)).is_ok();
    Plan {
        id: staged.id.clone(),
        scopes: staged.manifest.scopes.clone(),
        bytes: staged.bytes,
        files: vec![PlannedFile { name: DATABASE_FILE.to_owned(), bytes: staged.bytes, exists }],
        schema_version: staged.manifest.schema_version,
        created_unix_ms: staged.manifest.created_unix_ms,
    }
}

/// Replaces the database in `root` with the staged snapshot. Nothing is written unless `confirm` is `true`; with
/// `confirm` false the function returns an empty outcome and leaves `root` untouched (dry run, decision D8).
///
/// Order of operations for a confirmed restore: the manifest is re-verified against the staged bytes; when a
/// database already exists, a pre-restore snapshot of it (consistent `VACUUM INTO` copy plus a JSON manifest
/// sidecar under `<root>/pre-restore/`) is taken first and its absence aborts the restore; the staged snapshot is
/// written to a fresh temporary file in `root` and verified for real (integrity check, schema version equal to
/// the manifest's, one read query); only then are the old `-wal`/`-shm` sidecars removed and the temp file
/// renamed over `dirigent.sqlite3`. Any inconsistency aborts before the target is touched — there is no partial
/// restore.
///
/// The caller must stop the server before applying a restore (or restart it right after): a running process
/// keeps its open database file and would not notice the swap.
///
/// # Errors
///
/// [`BackupError::Manifest`] when the staged snapshot disagrees with its manifest or fails verification,
/// [`BackupError::Overwrite`] when a database exists and `overwrite` is false, [`BackupError::Snapshot`] when the
/// pre-restore snapshot cannot be taken, and [`BackupError::Io`] for a failed write or a `root` that does not
/// exist.
pub fn restore(
    staged: &Staged,
    root: &Path,
    confirm: bool,
    overwrite: bool,
) -> Result<RestoreOutcome, BackupError> {
    if !confirm {
        return Ok(RestoreOutcome { written: Vec::new(), pre_snapshot: None });
    }
    verify_against_manifest(&staged.manifest, &staged.database)?;
    let root = fs::canonicalize(root)?;
    let target = root.join(DATABASE_FILE);
    let exists = fs::symlink_metadata(&target).is_ok();
    if exists && !overwrite {
        return Err(BackupError::Overwrite(target.display().to_string()));
    }
    let pre_snapshot = if exists { Some(take_pre_restore_snapshot(&target, &root)?) } else { None };

    let stamp = RESTORE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = root.join(format!(".dirigent-restore-{}-{stamp}.tmp", std::process::id()));
    let verified = write_and_verify(&tmp, staged);
    let written_version = match verified {
        Ok(version) => version,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    };
    if written_version != staged.manifest.schema_version {
        let _ = fs::remove_file(&tmp);
        return Err(BackupError::Manifest(format!(
            "restored database is schema version {written_version}, manifest says {}",
            staged.manifest.schema_version
        )));
    }
    // The replaced database's sidecars must not survive it; a stale WAL against the new file would corrupt reads.
    // The pre-restore snapshot above already holds the old state consistently, so a failure here is not fatal to
    // recoverability, but a leftover `-wal` would pair wrongly with the new file — treat removal errors as fatal
    // before the swap, while the old database is still untouched.
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", target.display()));
        match fs::remove_file(&sidecar) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                let _ = fs::remove_file(&tmp);
                return Err(BackupError::Io(err));
            }
        }
    }
    fs::rename(&tmp, &target)?;
    if let Ok(dir_file) = File::open(&root) {
        let _ = dir_file.sync_all();
    }
    Ok(RestoreOutcome { written: vec![target], pre_snapshot })
}

/// Snapshots the current database in `root` into `<root>/pre-restore/` and writes its JSON manifest sidecar.
/// Returns the snapshot path. Any failure aborts the restore before the target is touched.
fn take_pre_restore_snapshot(target: &Path, root: &Path) -> Result<PathBuf, BackupError> {
    let dir = root.join("pre-restore");
    fs::create_dir_all(&dir)?;
    let stamp = dirigent_store::now_unix_ms();
    let dest = dir.join(format!("dirigent-pre-restore-{stamp}.sqlite3"));
    let info = dirigent_store::snapshot_database(target, &dest)
        .map_err(|err| BackupError::Snapshot(format!("pre-restore snapshot failed: {err}")))?;
    let sidecar = PathBuf::from(format!("{}.manifest.json", dest.display()));
    let body = serde_json::json!({
        "kind": "pre-restore-snapshot",
        "created_unix_ms": stamp,
        "schema_version_before": info.schema_version,
        "file": dest.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        "bytes": info.bytes,
        "sha256": info.sha256,
    });
    let text = serde_json::to_vec_pretty(&body)
        .map_err(|err| BackupError::Snapshot(format!("cannot serialise pre-restore manifest: {err}")))?;
    fs::write(&sidecar, text)
        .map_err(|err| BackupError::Snapshot(format!("cannot write pre-restore manifest: {err}")))?;
    Ok(dest)
}

/// Writes the staged snapshot to a fresh temp file, fsyncs it, and verifies it read-only. Returns the schema
/// version the verification found.
fn write_and_verify(tmp: &Path, staged: &Staged) -> Result<i64, BackupError> {
    {
        let mut file = OpenOptions::new().write(true).create_new(true).open(tmp)?;
        file.write_all(&staged.database)?;
        file.sync_all()?;
    }
    dirigent_store::verify_database(tmp).map_err(|err| {
        BackupError::Manifest(format!("restored database failed verification (integrity/schema/read): {err}"))
    })
}
