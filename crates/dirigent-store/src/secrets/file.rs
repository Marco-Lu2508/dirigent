//! On-disk layout of the secrets store: the key file, the values file and atomic, private writes.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::SecretError;
use super::crypto::{self, KeyBytes, NONCE_LEN};

/// File name of the base64 key inside the secrets directory.
const KEY_FILE: &str = "key";
/// File name of the encrypted values inside the secrets directory.
pub(crate) const VALUES_FILE: &str = "values.enc";
/// Version of the values file format. Readers reject any other value.
const FORMAT_VERSION: u32 = 1;

/// The values file: one encrypted entry per (scope, name) pair.
#[derive(Serialize, Deserialize)]
pub(crate) struct ValuesDoc {
    version: u32,
    #[serde(default)]
    entries: Vec<Entry>,
}

/// One sealed value. Only the nonce and ciphertext are secret-derived; scope and name are plain metadata.
#[derive(Serialize, Deserialize)]
pub(crate) struct Entry {
    scope: String,
    name: String,
    #[serde(rename = "nonce")]
    nonce_b64: String,
    #[serde(rename = "ciphertext")]
    ciphertext_b64: String,
}

impl Entry {
    /// Decodes the stored nonce. Fails closed on malformed base64 or a wrong length.
    pub(crate) fn nonce(&self) -> Result<[u8; NONCE_LEN], SecretError> {
        let raw = BASE64_STANDARD.decode(&self.nonce_b64).map_err(|_| SecretError::Malformed)?;
        <[u8; NONCE_LEN]>::try_from(raw).map_err(|_| SecretError::Malformed)
    }

    /// Decodes the stored ciphertext, including its authentication tag.
    pub(crate) fn ciphertext(&self) -> Result<Vec<u8>, SecretError> {
        BASE64_STANDARD.decode(&self.ciphertext_b64).map_err(|_| SecretError::Malformed)
    }
}

impl ValuesDoc {
    /// An empty document in the current format.
    pub(crate) fn empty() -> Self {
        Self { version: FORMAT_VERSION, entries: Vec::new() }
    }

    /// Finds the entry for `scope` and `name`, if any.
    pub(crate) fn find(&self, scope: &str, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.scope == scope && e.name == name)
    }

    /// Replaces or inserts the sealed value for `scope` and `name`.
    pub(crate) fn upsert(&mut self, scope: &str, name: &str, nonce: &[u8; NONCE_LEN], ciphertext: &[u8]) {
        let entry = Entry {
            scope: scope.to_owned(),
            name: name.to_owned(),
            nonce_b64: BASE64_STANDARD.encode(nonce),
            ciphertext_b64: BASE64_STANDARD.encode(ciphertext),
        };
        match self.entries.iter_mut().find(|e| e.scope == scope && e.name == name) {
            Some(existing) => *existing = entry,
            None => self.entries.push(entry),
        }
    }

    /// Removes the entry for `scope` and `name`. Returns whether one existed.
    pub(crate) fn remove(&mut self, scope: &str, name: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !(e.scope == scope && e.name == name));
        self.entries.len() != before
    }

    /// Names stored under `scope`, sorted.
    pub(crate) fn names(&self, scope: &str) -> Vec<String> {
        let mut names: Vec<String> =
            self.entries.iter().filter(|e| e.scope == scope).map(|e| e.name.clone()).collect();
        names.sort();
        names
    }
}

/// Creates the secrets directory if needed and makes it private (0700).
pub(crate) fn ensure_private_dir(dir: &Path) -> Result<(), SecretError> {
    fs::create_dir_all(dir)?;
    set_mode(dir, 0o700)
}

/// Loads the key file, or creates it with a fresh random key when it does not exist.
pub(crate) fn load_or_create_key(dir: &Path) -> Result<KeyBytes, SecretError> {
    let path = dir.join(KEY_FILE);
    match read_key_file(&path) {
        Ok(key) => Ok(key),
        Err(SecretError::Io(e)) if e.kind() == ErrorKind::NotFound => create_key_file(&path),
        Err(e) => Err(e),
    }
}

/// Reads and decodes an existing key file. Refuses files that group or others can read.
fn read_key_file(path: &Path) -> Result<KeyBytes, SecretError> {
    check_private(path)?;
    let text = Zeroizing::new(fs::read_to_string(path)?);
    crypto::decode_key(&text)
}

/// Creates a new key file (mode 0600). If another writer created it first, reads theirs instead.
fn create_key_file(path: &Path) -> Result<KeyBytes, SecretError> {
    let key = crypto::random_key()?;
    let text = crypto::encode_key(&key);
    match open_private_new(path) {
        Ok(mut file) => {
            file.write_all(text.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            sync_dir(path)?;
            Ok(key)
        }
        Err(SecretError::Io(e)) if e.kind() == ErrorKind::AlreadyExists => read_key_file(path),
        Err(e) => Err(e),
    }
}

/// Reads the values file. A missing file is an empty store. Any other problem fails closed.
pub(crate) fn read_values(dir: &Path) -> Result<ValuesDoc, SecretError> {
    match fs::read(dir.join(VALUES_FILE)) {
        Ok(bytes) => {
            let doc: ValuesDoc = serde_json::from_slice(&bytes).map_err(|_| SecretError::Malformed)?;
            if doc.version != FORMAT_VERSION {
                return Err(SecretError::Malformed);
            }
            Ok(doc)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(ValuesDoc::empty()),
        Err(e) => Err(e.into()),
    }
}

/// Replaces the values file atomically: write a private temp file, fsync it, rename, fsync the directory.
pub(crate) fn write_values(dir: &Path, doc: &ValuesDoc) -> Result<(), SecretError> {
    let bytes = Zeroizing::new(serde_json::to_vec(doc).map_err(|_| SecretError::Malformed)?);
    let target = dir.join(VALUES_FILE);
    let tmp = dir.join(format!(
        ".{VALUES_FILE}.tmp-{}",
        BASE64_URL_SAFE_NO_PAD.encode(crypto::random_bytes::<8>()?.as_slice())
    ));
    let result = write_temp_and_rename(&tmp, &target, &bytes);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn write_temp_and_rename(tmp: &Path, target: &Path, bytes: &[u8]) -> Result<(), SecretError> {
    let mut file = open_private_new(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, target)?;
    sync_dir(target)
}

/// Creates a new file that only the owner can read and write (0600). Fails if the path exists.
fn open_private_new(path: &Path) -> Result<File, SecretError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

/// Fsyncs the directory that holds `path`, so a rename or create survives a crash.
fn sync_dir(path: &Path) -> Result<(), SecretError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Sets Unix permission bits. A no-op on platforms without them.
fn set_mode(path: &Path, mode: u32) -> Result<(), SecretError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

/// Rejects a file that group or other users can access.
fn check_private(path: &Path) -> Result<(), SecretError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)?.permissions().mode();
        if mode & 0o077 != 0 {
            return Err(SecretError::KeyFilePermissions);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
