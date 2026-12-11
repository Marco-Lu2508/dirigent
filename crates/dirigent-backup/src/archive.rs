//! Writing backups: a consistent SQLite snapshot of the real database (settings, projects and tasks are rows in
//! `dirigent.sqlite3`, not JSON files) plus a manifest with schema version, timestamp and per-file SHA-256,
//! streamed into an encrypted tar with a SHA-256 of the output file. An empty result is an error, never a success.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use age::secrecy::SecretString;
use dirigent_types::platform::{BackupReport, BackupScope};
use sha2::{Digest, Sha256};

use crate::manifest::{
    DATABASE_FILE, MANIFEST_FILE, MANIFEST_FORMAT, MANIFEST_VERSION, Manifest, ManifestFile,
};
use crate::{BackupError, crypto};

/// Monotonic counter keeping simultaneous in-process snapshot temp names apart.
static SNAPSHOT_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A temporary snapshot file that removes itself on drop.
struct TempSnapshot(PathBuf);

impl TempSnapshot {
    fn new() -> Self {
        let stamp = SNAPSHOT_COUNTER.fetch_add(1, Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!(
            "dirigent-backup-snapshot-{}-{}-{}.sqlite3",
            std::process::id(),
            dirigent_store::now_unix_ms(),
            stamp
        )))
    }
}

impl Drop for TempSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// A writer that counts and hashes every byte it passes on.
pub struct HashWriter<W> {
    inner: W,
    hasher: Sha256,
    bytes: u64,
}

impl<W: Write> HashWriter<W> {
    /// Wraps `inner` with an empty digest and a zero count.
    pub fn new(inner: W) -> Self {
        Self { inner, hasher: Sha256::new(), bytes: 0 }
    }

    /// Returns the inner writer, the number of bytes written and the lowercase hex SHA-256 of them.
    pub fn into_parts(self) -> (W, u64, String) {
        let digest = self.hasher.finalize();
        (self.inner, self.bytes, crypto::hex(&digest))
    }
}

impl<W: Write> Write for HashWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Writes an encrypted backup to `out_path`. `build` appends the entries; the container prefix and the stream
/// trailer are written by this function.
///
/// # Errors
///
/// [`BackupError::Io`] for file failures, [`BackupError::Encrypt`] if the encryptor cannot start, and the error of
/// `build` when it fails.
pub fn seal<F>(out_path: &Path, passphrase: &SecretString, build: F) -> Result<BackupReport, BackupError>
where
    F: FnOnce(&mut tar::Builder<age::stream::StreamWriter<HashWriter<File>>>) -> io::Result<()>,
{
    let mut file = HashWriter::new(File::create(out_path)?);
    file.write_all(&crypto::prefix())?;
    let stream = crypto::encrypt_stream(passphrase, file)?;
    let mut builder = tar::Builder::new(stream);
    build(&mut builder)?;
    builder.finish()?;
    let stream = builder.into_inner()?;
    let hashed = stream.finish()?;
    let (file, bytes, sha256) = hashed.into_parts();
    file.sync_all()?;
    Ok(BackupReport { path: out_path.display().to_string(), bytes, sha256 })
}

/// Writes a backup of `data_root`: a consistent snapshot of the real database
/// (`<data_root>/dirigent.sqlite3`, taken with `VACUUM INTO`, WAL content included) plus a manifest holding the
/// schema version, the creation timestamp and the size and SHA-256 of the snapshot. All scopes live in that one
/// database, so every scope selection yields the same full snapshot; the manifest records which scopes were asked
/// for. A missing database or an empty selection is an error — a backup that holds nothing is never reported as
/// success.
///
/// # Errors
///
/// [`BackupError::Snapshot`] when no database exists to snapshot or the snapshot fails,
/// [`BackupError::Io`] for file failures, [`BackupError::Encrypt`] if the encryptor cannot start.
pub fn write_backup(
    data_root: &Path,
    scopes: &[BackupScope],
    passphrase: &SecretString,
    out_path: &Path,
) -> Result<BackupReport, BackupError> {
    let mut wanted: Vec<BackupScope> = Vec::new();
    for scope in scopes {
        if !wanted.contains(scope) {
            wanted.push(*scope);
        }
    }
    if wanted.is_empty() {
        return Err(BackupError::Snapshot(
            "no backup scopes selected; refusing to write an empty backup".to_owned(),
        ));
    }
    let db_path = data_root.join(DATABASE_FILE);
    if !db_path.is_file() {
        return Err(BackupError::Snapshot(
            "no database (dirigent.sqlite3) in the data directory; refusing to write an empty backup"
                .to_owned(),
        ));
    }
    let snapshot = TempSnapshot::new();
    let info = dirigent_store::snapshot_database(&db_path, &snapshot.0)
        .map_err(|err| BackupError::Snapshot(err.to_string()))?;
    if info.bytes == 0 {
        return Err(BackupError::Snapshot(
            "database snapshot is empty; refusing to write an empty backup".to_owned(),
        ));
    }
    let manifest = Manifest {
        format: MANIFEST_FORMAT.to_owned(),
        manifest_version: MANIFEST_VERSION,
        created_unix_ms: dirigent_store::now_unix_ms(),
        schema_version: info.schema_version,
        scopes: wanted,
        files: vec![ManifestFile { name: DATABASE_FILE.to_owned(), bytes: info.bytes, sha256: info.sha256 }],
    };
    let manifest_bytes = serde_json::to_vec(&manifest)
        .map_err(|err| BackupError::Snapshot(format!("cannot serialise manifest: {err}")))?;
    seal(out_path, passphrase, |builder| {
        append_entry(builder, MANIFEST_FILE, &manifest_bytes)?;
        let mut header = tar::Header::new_gnu();
        header.set_size(info.bytes);
        header.set_mode(0o600);
        header.set_entry_type(tar::EntryType::Regular);
        let mut db_file = File::open(&snapshot.0)?;
        builder.append_data(&mut header, DATABASE_FILE, &mut db_file)?;
        Ok(())
    })
}

/// Appends one in-memory entry with mode `0600`.
fn append_entry(
    builder: &mut tar::Builder<age::stream::StreamWriter<HashWriter<File>>>,
    name: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_entry_type(tar::EntryType::Regular);
    builder.append_data(&mut header, name, bytes)
}
