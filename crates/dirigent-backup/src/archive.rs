//! Writing backups: a tar stream of the chosen scopes, encrypted on the fly, with a SHA-256 of the output file.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use age::secrecy::SecretString;
use dirigent_types::platform::{BackupReport, BackupScope};
use sha2::{Digest, Sha256};

use crate::{BackupError, crypto};

/// The file name a scope occupies inside the archive and inside the data root.
#[must_use]
pub fn scope_file(scope: BackupScope) -> &'static str {
    match scope {
        BackupScope::Settings => "settings.json",
        BackupScope::Projects => "projects.json",
        BackupScope::Tasks => "tasks.json",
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

/// Writes a backup of the given scopes, read from `data_root`. A scope whose file does not exist yet is left out.
///
/// # Errors
///
/// As [`seal`], plus [`BackupError::Io`] for a scope file that exists but cannot be read.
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
    let mut files = Vec::new();
    for scope in wanted {
        let path = data_root.join(scope_file(scope));
        match fs::read(&path) {
            Ok(bytes) => files.push((scope_file(scope), bytes)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(BackupError::Io(err)),
        }
    }
    seal(out_path, passphrase, |builder| {
        for (name, bytes) in &files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o600);
            header.set_entry_type(tar::EntryType::Regular);
            builder.append_data(&mut header, name, bytes.as_slice())?;
        }
        Ok(())
    })
}
