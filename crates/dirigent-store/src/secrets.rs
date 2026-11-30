//! Encrypted secrets for agent credentials: XChaCha20-Poly1305 values in `<data_dir>/secrets/values.enc`.
//!
//! The key comes from the caller (typically `DIRIGENT_SECRET_KEY`) or from `<data_dir>/secrets/key`. No value,
//! key or plaintext ever appears in `Debug` output or in an error message.

mod crypto;
mod file;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use zeroize::Zeroizing;

use crypto::{KeyBytes, NONCE_LEN};

/// Errors from the secrets store. Messages never contain a key, a nonce or a value.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// Reading or writing the secrets directory failed.
    #[error("secrets I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The key text is not base64 of exactly 32 bytes.
    #[error("secret key is not base64 of 32 bytes")]
    InvalidKey,
    /// The key file is readable by group or other users.
    #[error("secret key file must be readable only by its owner (mode 0600)")]
    KeyFilePermissions,
    /// The operating system random generator failed.
    #[error("could not read from the operating system random generator")]
    Random,
    /// The values file or a stored entry is not in the expected format.
    #[error("secrets file is malformed")]
    Malformed,
    /// A value could not be sealed.
    #[error("could not encrypt secret")]
    Encrypt,
    /// Authentication failed: the wrong key, a tampered file, or a value stored under another name.
    #[error("could not decrypt secret: wrong key or the stored data was altered")]
    Decrypt,
    /// No value is stored under the given scope and name.
    #[error("secret not found")]
    NotFound,
    /// Scope and name must be non-empty and must not contain a NUL byte.
    #[error("secret scope and name must be non-empty and must not contain NUL")]
    InvalidName,
    /// An earlier writer panicked while it held the lock.
    #[error("secrets lock was poisoned by an earlier panic")]
    Poisoned,
}

/// Encrypted, scoped secret storage. Writes are serialised through one lock.
pub struct SecretStore {
    dir: PathBuf,
    key: KeyBytes,
    write_lock: Mutex<()>,
}

impl fmt::Debug for SecretStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The key is deliberately omitted; `finish_non_exhaustive` marks the omission.
        f.debug_struct("SecretStore").field("dir", &self.dir).finish_non_exhaustive()
    }
}

impl SecretStore {
    /// Opens the store under `data_dir/secrets`, creating it if needed.
    ///
    /// If `env_key` is `Some`, it is the base64 key and the key file is not read. Otherwise the key is read from
    /// `secrets/key`, which is created with mode 0600 on first use.
    ///
    /// # Errors
    ///
    /// Fails if the key is malformed, the key file is not private, or the directory cannot be prepared.
    pub fn open(data_dir: &Path, env_key: Option<&str>) -> Result<Self, SecretError> {
        let dir = data_dir.join("secrets");
        file::ensure_private_dir(&dir)?;
        let key = match env_key {
            Some(text) => crypto::decode_key(text)?,
            None => file::load_or_create_key(&dir)?,
        };
        Ok(Self { dir, key, write_lock: Mutex::new(()) })
    }

    /// Stores `value` under `scope` and `name`, replacing any previous value.
    ///
    /// # Errors
    ///
    /// Fails on an invalid name, a poisoned lock, or any I/O or encryption error.
    pub fn put(&self, scope: &str, name: &str, value: &[u8]) -> Result<(), SecretError> {
        check_name(scope, name)?;
        let _guard = self.write_lock.lock().map_err(|_| SecretError::Poisoned)?;
        let mut doc = file::read_values(&self.dir)?;
        let nonce = crypto::random_bytes::<NONCE_LEN>()?;
        let aad = associated_data(scope, name);
        let sealed = crypto::seal(&self.key, &nonce, &aad, value)?;
        doc.upsert(scope, name, &nonce, &sealed);
        file::write_values(&self.dir, &doc)
    }

    /// Returns the value stored under `scope` and `name`. The buffer is zeroised when dropped.
    ///
    /// # Errors
    ///
    /// [`SecretError::NotFound`] if nothing is stored there. [`SecretError::Decrypt`] if authentication fails,
    /// which covers a wrong key, a tampered file and a ciphertext moved to another name.
    pub fn get(&self, scope: &str, name: &str) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        check_name(scope, name)?;
        let doc = file::read_values(&self.dir)?;
        let entry = doc.find(scope, name).ok_or(SecretError::NotFound)?;
        let nonce = entry.nonce()?;
        let ciphertext = entry.ciphertext()?;
        crypto::open(&self.key, &nonce, &associated_data(scope, name), &ciphertext)
    }

    /// Removes the value under `scope` and `name`.
    ///
    /// # Errors
    ///
    /// [`SecretError::NotFound`] if nothing is stored there.
    pub fn delete(&self, scope: &str, name: &str) -> Result<(), SecretError> {
        check_name(scope, name)?;
        let _guard = self.write_lock.lock().map_err(|_| SecretError::Poisoned)?;
        let mut doc = file::read_values(&self.dir)?;
        if !doc.remove(scope, name) {
            return Err(SecretError::NotFound);
        }
        file::write_values(&self.dir, &doc)
    }

    /// Lists the names stored under `scope`, sorted. Values are not decrypted.
    ///
    /// # Errors
    ///
    /// Fails if the values file cannot be read or is malformed.
    pub fn names(&self, scope: &str) -> Result<Vec<String>, SecretError> {
        Ok(file::read_values(&self.dir)?.names(scope))
    }
}

/// Binds a ciphertext to its scope and name, so swapping two entries makes decryption fail.
fn associated_data(scope: &str, name: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(scope.len() + name.len() + 8);
    aad.extend_from_slice(&(scope.len() as u64).to_be_bytes());
    aad.extend_from_slice(scope.as_bytes());
    aad.extend_from_slice(name.as_bytes());
    aad
}

fn check_name(scope: &str, name: &str) -> Result<(), SecretError> {
    let bad = |s: &str| s.is_empty() || s.contains('\0');
    if bad(scope) || bad(name) {
        return Err(SecretError::InvalidName);
    }
    Ok(())
}
