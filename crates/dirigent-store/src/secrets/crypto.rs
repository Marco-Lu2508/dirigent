//! Key decoding, random generation and XChaCha20-Poly1305 sealing for the secrets store.

use base64::prelude::{BASE64_STANDARD, Engine as _};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use zeroize::Zeroizing;

use crate::secrets::SecretError;

/// Length of the store key in bytes (XChaCha20-Poly1305 uses 256-bit keys).
pub(crate) const KEY_LEN: usize = 32;
/// Length of an XChaCha20-Poly1305 nonce in bytes.
pub(crate) const NONCE_LEN: usize = 24;

/// Key material that is wiped from memory when dropped.
pub(crate) type KeyBytes = Zeroizing<[u8; KEY_LEN]>;

/// Fills a fresh buffer with bytes from the operating system random generator.
pub(crate) fn random_bytes<const N: usize>() -> Result<Zeroizing<[u8; N]>, SecretError> {
    let mut buf = Zeroizing::new([0u8; N]);
    getrandom::fill(buf.as_mut_slice()).map_err(|_| SecretError::Random)?;
    Ok(buf)
}

/// Generates a new random store key.
pub(crate) fn random_key() -> Result<KeyBytes, SecretError> {
    random_bytes::<KEY_LEN>()
}

/// Decodes a base64 key text into 32 bytes. The error never includes the input.
pub(crate) fn decode_key(text: &str) -> Result<KeyBytes, SecretError> {
    let raw = Zeroizing::new(BASE64_STANDARD.decode(text.trim()).map_err(|_| SecretError::InvalidKey)?);
    if raw.len() != KEY_LEN {
        return Err(SecretError::InvalidKey);
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&raw);
    Ok(key)
}

/// Encodes a key as base64 for the key file.
pub(crate) fn encode_key(key: &KeyBytes) -> Zeroizing<String> {
    Zeroizing::new(BASE64_STANDARD.encode(key.as_slice()))
}

/// Encrypts `plaintext`, binding it to `aad`. The caller must never reuse a nonce with the same key.
pub(crate) fn seal(
    key: &KeyBytes,
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, SecretError> {
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_slice()).map_err(|_| SecretError::InvalidKey)?;
    cipher.encrypt(&XNonce::from(*nonce), Payload { msg: plaintext, aad }).map_err(|_| SecretError::Encrypt)
}

/// Decrypts and authenticates `ciphertext`. Any mismatch in key, nonce, associated data or bytes fails closed.
pub(crate) fn open(
    key: &KeyBytes,
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext: &[u8],
) -> Result<Zeroizing<Vec<u8>>, SecretError> {
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_slice()).map_err(|_| SecretError::InvalidKey)?;
    cipher
        .decrypt(&XNonce::from(*nonce), Payload { msg: ciphertext, aad })
        .map(Zeroizing::new)
        .map_err(|_| SecretError::Decrypt)
}
