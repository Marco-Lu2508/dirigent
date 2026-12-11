//! Self-update of Dirigent (plan `docs/plans/P5-platform.md`, decisions D10 to D12, task PFP4).
//!
//! The order is fixed: the signed manifest is verified against the release key compiled into the binary, then the
//! artifact is checked against the digest in that manifest, and only then is anything written. Writes go to a staging
//! file next to the running binary; the replacement is an atomic rename, the previous binary is kept, and a failed
//! self-check restores it. This crate does no network I/O: the server fetches bytes and hands them in.

pub mod apply;
pub mod manifest;
pub mod rollback;
pub mod verify;

pub use manifest::Manifest;
pub use rollback::{ApplyStatus, apply_binary, health_check, restore_previous};
pub use verify::{check_version, sha256_hex, verify_artifact, verify_manifest};

/// Errors of the update service. No variant carries key material.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    /// The manifest signature does not verify against the release key.
    #[error("update manifest signature is not valid for the release key")]
    BadSignature,
    /// The artifact digest does not match the digest in the signed manifest.
    #[error("artifact digest does not match the signed manifest")]
    DigestMismatch,
    /// The download ended before the size stated in the signed manifest.
    #[error("artifact is truncated: expected {expected} bytes, got {got}")]
    Truncated {
        /// Size stated in the signed manifest.
        expected: u64,
        /// Bytes actually received.
        got: u64,
    },
    /// A download exceeds its size limit.
    #[error("download exceeds the size limit of {limit} bytes")]
    TooLarge {
        /// The limit in bytes.
        limit: u64,
    },
    /// The URL is not `https://`.
    #[error("update URL is not https")]
    InsecureUrl,
    /// The request was redirected, or the final URL names another host.
    #[error("update request moved to another host")]
    HostChanged,
    /// The candidate does not move past the running version and no downgrade was requested.
    #[error("version {candidate} does not move past running version {current}")]
    NotNewer {
        /// The running version.
        current: String,
        /// The offered version.
        candidate: String,
    },
    /// A version string or manifest could not be parsed.
    #[error("update manifest is malformed: {0}")]
    BadManifest(String),
    /// A filesystem operation failed.
    #[error("update filesystem operation failed: {0}")]
    Io(String),
}

impl From<std::io::Error> for UpdateError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.kind().to_string())
    }
}
