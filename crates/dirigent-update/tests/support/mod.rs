//! Shared fixtures for the update tests. Keys are generated at run time; nothing here is a real release key.
#![allow(dead_code, clippy::expect_used, clippy::unwrap_used)] // each test binary uses a different part of the fixtures

use dirigent_update::manifest::Manifest;
use dirigent_update::verify::sha256_hex;
use ed25519_compact::{KeyPair, PublicKey, SecretKey};

/// A signed release: the manifest bytes, their signature, and the artifact they describe.
pub struct Release {
    /// The exact manifest bytes the signature covers.
    pub manifest_bytes: Vec<u8>,
    /// Signature over `manifest_bytes`.
    pub signature: Vec<u8>,
    /// The artifact (a fake binary) the manifest names.
    pub artifact: Vec<u8>,
    /// The public half of the signing key, which tests hand to `verify_manifest`.
    pub public: PublicKey,
}

/// A fresh test key pair, generated at run time.
pub fn test_keypair() -> KeyPair {
    KeyPair::generate()
}

/// Signs `bytes` with `secret`.
pub fn sign(secret: &SecretKey, bytes: &[u8]) -> Vec<u8> {
    secret.sign(bytes, None).as_ref().to_vec()
}

/// Builds a release signed with `key`: the artifact, a manifest that names it, and the signature.
pub fn release(key: &KeyPair, version: &str, artifact: &[u8]) -> Release {
    let manifest = Manifest {
        version: version.to_owned(),
        artifact_url: "https://updates.example.invalid/dirigent".to_owned(),
        sha256: sha256_hex(artifact),
        size: artifact.len() as u64,
    };
    let manifest_bytes = serde_json::to_vec(&manifest).expect("manifest serialises");
    let signature = sign(&key.sk, &manifest_bytes);
    Release { manifest_bytes, signature, artifact: artifact.to_vec(), public: key.pk }
}

/// Flips the lowest bit of the byte at `index`. `index` must be inside `bytes`.
pub fn flip_bit(bytes: &[u8], index: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[index] ^= 0x01;
    out
}
