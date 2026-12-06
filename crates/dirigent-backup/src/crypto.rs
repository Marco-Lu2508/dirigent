//! Authenticated encryption of the backup stream with `age` (passphrase recipient, scrypt, ChaCha20-Poly1305).
//!
//! The age header carries the scrypt salt and work factor and the per-file nonce, so every archive has a fresh
//! random salt and nonce chosen by the `age` crate. The container prefix before it holds a magic and a version.

use std::fmt::Write as _;
use std::io::{BufRead, Read, Write};

use age::secrecy::SecretString;

use crate::BackupError;

/// Identifies a Dirigent backup file. Checked before any decryption.
pub const MAGIC: &[u8; 16] = b"DIRIGENT-BACKUP\n";

/// Format version of the container. A reader refuses every other value.
pub const VERSION: u8 = 1;

/// Length of the plaintext container prefix: the magic followed by the version byte.
pub const PREFIX_LEN: usize = MAGIC.len() + 1;

/// scrypt work factor (log2 N) used for writing. Restore accepts no higher value, so a hostile file cannot force
/// a larger memory cost than the writer used.
pub const WORK_FACTOR: u8 = 18;

/// The container prefix bytes: the magic and the version.
#[must_use]
pub fn prefix() -> [u8; PREFIX_LEN] {
    let mut out = [0u8; PREFIX_LEN];
    out[..MAGIC.len()].copy_from_slice(MAGIC);
    out[MAGIC.len()] = VERSION;
    out
}

/// Starts an encrypted stream that writes its ciphertext to `out`. Call `finish` on the result when done.
///
/// # Errors
///
/// [`BackupError::Encrypt`] if the recipient or encryptor cannot be built, [`BackupError::Io`] if the header
/// cannot be written.
pub fn encrypt_stream<W: Write>(
    passphrase: &SecretString,
    out: W,
) -> Result<age::stream::StreamWriter<W>, BackupError> {
    let mut recipient = age::scrypt::Recipient::new(passphrase.clone());
    recipient.set_work_factor(WORK_FACTOR);
    let encryptor = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
        .map_err(|_| BackupError::Encrypt)?;
    encryptor.wrap_output(out).map_err(BackupError::Io)
}

/// Opens the decrypted reader of a stream written by [`encrypt_stream`]. Reads fail with [`BackupError::Decrypt`]
/// when the passphrase is wrong or any header, chunk or tag does not authenticate.
///
/// # Errors
///
/// [`BackupError::Decrypt`] if the header does not parse or the passphrase does not unlock the file key.
pub fn decrypt_stream<R: BufRead>(passphrase: &SecretString, input: R) -> Result<impl Read, BackupError> {
    let decryptor = age::Decryptor::new_buffered(input).map_err(|_| BackupError::Decrypt)?;
    let mut identity = age::scrypt::Identity::new(passphrase.clone());
    identity.set_max_work_factor(WORK_FACTOR);
    decryptor.decrypt(std::iter::once(&identity as &dyn age::Identity)).map_err(|_| BackupError::Decrypt)
}

/// Reads and checks the container prefix. Returns [`BackupError::BadHeader`] on any other bytes.
///
/// # Errors
///
/// [`BackupError::BadHeader`] if the prefix is short, has another magic, or has another version.
pub fn check_prefix<R: Read>(input: &mut R) -> Result<(), BackupError> {
    let mut found = [0u8; PREFIX_LEN];
    input.read_exact(&mut found).map_err(|_| BackupError::BadHeader)?;
    if found == prefix() { Ok(()) } else { Err(BackupError::BadHeader) }
}

/// Lowercase hex of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // INVARIANT: writing to a String cannot fail.
        let _ = write!(out, "{b:02x}");
    }
    out
}
