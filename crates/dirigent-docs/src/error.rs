//! Error type of the document crate. No variant carries a path, a file's bytes or an OS message.

use std::io::ErrorKind;

/// Why a document could not be previewed. Every malformed or hostile input maps to one of these; none panics.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocsError {
    /// The input, or the text read from it, is larger than the limit.
    #[error("document is too large")]
    TooLarge,
    /// The archive holds more entries than the limit.
    #[error("archive has too many entries")]
    TooManyEntries,
    /// The archive declares or expands to more data than the limits allow.
    #[error("archive expands beyond the limits")]
    ZipBomb,
    /// An entry has an absolute name, a `..` component, a backslash, or is a symbolic link.
    #[error("archive entry is not allowed")]
    UnsafeEntry,
    /// The XML declares a DTD, which is refused so that no entity can expand.
    #[error("XML declares a DTD")]
    DtdRefused,
    /// The document is not well formed, is truncated, nests too deeply or has an unknown entity reference.
    #[error("document is malformed")]
    Malformed,
    /// The file extension is not one this crate previews.
    #[error("document kind is not supported")]
    Unsupported,
    /// The external converter is not installed or not enabled.
    #[error("converter is not available")]
    Unavailable,
    /// The external converter ran past its time limit and was killed.
    #[error("converter timed out")]
    Timeout,
    /// The external converter exited with a failure.
    #[error("converter failed")]
    ConverterFailed,
    /// An I/O operation failed; only the kind is kept.
    #[error("I/O error: {0:?}")]
    Io(ErrorKind),
}
