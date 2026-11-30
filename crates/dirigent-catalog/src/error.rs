//! Typed errors of the download and archive engines.
//!
//! Messages never contain URL query strings, because a query may carry a token.

use std::net::IpAddr;

use thiserror::Error;

/// Why a download failed or was refused.
#[derive(Debug, Error)]
pub enum FetchError {
    /// The URL does not parse, or it has no usable host.
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
    /// The expected checksum is not 64 hex digits, so it cannot name a cache file.
    #[error("invalid sha256: expected 64 hex digits")]
    InvalidChecksum,
    /// The scheme or the resolved address is not allowed by the policy.
    #[error("URL blocked by policy: {0}")]
    BlockedUrl(String),
    /// The host resolves to an address the policy refuses.
    #[error("address {0} is blocked by policy")]
    BlockedAddress(IpAddr),
    /// More redirects than the policy allows.
    #[error("more than {0} redirects")]
    TooManyRedirects(u8),
    /// The body is larger than the policy's byte cap.
    #[error("download exceeds {0} bytes")]
    TooLarge(u64),
    /// The connection ended, or the body was cut off, before all bytes arrived.
    #[error("download ended before all bytes arrived")]
    Incomplete,
    /// Connecting, waiting for headers or waiting for a body chunk took too long.
    #[error("download timed out")]
    Timeout,
    /// The content's sha256 is not the expected one. Nothing is kept.
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// The hash the caller pinned.
        expected: String,
        /// The hash of the bytes received.
        actual: String,
    },
    /// The server answered with a non-success status.
    #[error("server answered HTTP {0}")]
    Status(u16),
    /// A transport failure, described without the URL.
    #[error("network error: {0}")]
    Network(String),
    /// The HTTP client could not be built.
    #[error("HTTP client unavailable: {0}")]
    ClientInit(String),
    /// A local file-system failure in the cache or a seed directory.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Why an archive was refused or could not be unpacked.
#[derive(Debug, Error)]
pub enum ArchiveError {
    /// An entry would land outside the destination, or is a kind of entry that is never written.
    #[error("unsafe archive entry {name:?}: {reason}")]
    UnsafeEntry {
        /// The entry name as written in the archive.
        name: String,
        /// Why the entry was refused.
        reason: &'static str,
    },
    /// An entry-count or total-size cap was crossed.
    #[error("archive exceeds the {what} limit of {limit}")]
    LimitExceeded {
        /// Which cap was crossed, such as entries or bytes.
        what: &'static str,
        /// The cap that was crossed.
        limit: u64,
    },
    /// The archive data is corrupt or truncated.
    #[error("corrupt archive: {0}")]
    Corrupt(String),
    /// A local file-system failure while writing the tree.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
