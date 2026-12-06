//! Signature and digest checks (plan P5 decision D10). Nothing is written to disk before these pass.
//!
//! The Ed25519 signature covers the manifest bytes, and the manifest carries the artifact SHA-256. The release key
//! is compiled in; no key is ever taken from a download.

use ed25519_compact::{PublicKey, Signature};
use sha2::{Digest, Sha256};

use crate::UpdateError;
use crate::manifest::{self, Manifest};

/// The release public key, compiled into the binary. The release process replaces these bytes; the all-zero
/// placeholder is not a valid signing key, so every signature fails closed until the real key is inserted.
pub const RELEASE_PUBLIC_KEY: [u8; 32] = [0u8; 32];

/// Lowercase hex SHA-256 of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    digest.iter().fold(String::with_capacity(64), |mut out, byte| {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Verifies the manifest signature against `key`, then parses the manifest. A bad signature never reaches the parser.
pub fn verify_manifest(
    key: &PublicKey,
    manifest_bytes: &[u8],
    signature_bytes: &[u8],
) -> Result<Manifest, UpdateError> {
    let signature = Signature::from_slice(signature_bytes).map_err(|_| UpdateError::BadSignature)?;
    key.verify(manifest_bytes, &signature).map_err(|_| UpdateError::BadSignature)?;
    manifest::parse(manifest_bytes)
}

/// Checks the artifact against the signed size and digest. A short download is `Truncated`; equal size with a
/// different digest (including a single flipped bit) is `DigestMismatch`.
pub fn verify_artifact(manifest: &Manifest, artifact: &[u8]) -> Result<(), UpdateError> {
    let got = artifact.len() as u64;
    if got < manifest.size {
        return Err(UpdateError::Truncated { expected: manifest.size, got });
    }
    if got != manifest.size {
        return Err(UpdateError::DigestMismatch);
    }
    if sha256_hex(artifact) != manifest.sha256.to_ascii_lowercase() {
        return Err(UpdateError::DigestMismatch);
    }
    Ok(())
}

/// Parses a dotted numeric version such as `1.4.2` into its components.
fn parse_version(text: &str) -> Result<Vec<u64>, UpdateError> {
    text.split('.')
        .map(|part| part.parse::<u64>().map_err(|_| UpdateError::BadManifest(format!("version `{text}`"))))
        .collect()
}

/// Refuses a candidate that does not move past `current`, unless `allow_downgrade` is set (the explicit flag).
/// Missing trailing components count as zero, so `1.4` and `1.4.0` are equal.
pub fn check_version(current: &str, candidate: &str, allow_downgrade: bool) -> Result<(), UpdateError> {
    if allow_downgrade {
        parse_version(candidate)?;
        return Ok(());
    }
    let mut a = parse_version(current)?;
    let mut b = parse_version(candidate)?;
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    if b > a {
        Ok(())
    } else {
        Err(UpdateError::NotNewer { current: current.to_owned(), candidate: candidate.to_owned() })
    }
}
