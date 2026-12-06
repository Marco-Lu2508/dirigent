//! Import intake: decides what a posted file is before any session is created (P2 chat extras, CX7).
//!
//! Only the JSON Lines envelope from [`super::envelope`] imports. Markdown and HTML exports hold too little to
//! rebuild a session, so they are refused with [`ImportError::LossyFormat`] instead of being parsed. The file's
//! name and its first bytes decide the format; nothing inside the file is executed or trusted beyond the strict
//! envelope reader.

use dirigent_types::{ExportFormat, ImportError};

use super::envelope::{Envelope, read_envelope};

/// Reads a posted session file. `file_name` is the name the client sent; it only selects the lossy-format
/// error, the envelope itself is recognised by its header.
///
/// # Errors
/// - [`ImportError::LossyFormat`] for a `.md`/`.markdown` or `.html`/`.htm` name, or for content that starts like
///   an HTML page or a Markdown heading when the name does not settle it.
/// - Every error of [`read_envelope`] for anything else.
pub fn read_import(file_name: &str, bytes: &[u8]) -> Result<Envelope, ImportError> {
    if let Some(format) = lossy_format_by_name(file_name) {
        return Err(ImportError::LossyFormat(format));
    }
    let envelope = read_envelope(bytes);
    if matches!(envelope, Err(ImportError::NotEnvelope))
        && let Some(format) = lossy_format_by_content(bytes)
    {
        return Err(ImportError::LossyFormat(format));
    }
    envelope
}

/// The lossy format a file name announces, if any. Matching is ASCII case-insensitive.
fn lossy_format_by_name(file_name: &str) -> Option<ExportFormat> {
    let extension = std::path::Path::new(file_name).extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown") {
        Some(ExportFormat::Markdown)
    } else if extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm") {
        Some(ExportFormat::Html)
    } else {
        None
    }
}

/// Sniffs the first non-blank bytes of a file that is not an envelope: an HTML page or a Markdown heading.
fn lossy_format_by_content(bytes: &[u8]) -> Option<ExportFormat> {
    let head = bytes.iter().copied().skip_while(u8::is_ascii_whitespace).take(16).collect::<Vec<u8>>();
    let head = head.to_ascii_lowercase();
    if head.starts_with(b"<!doctype html") || head.starts_with(b"<html") {
        Some(ExportFormat::Html)
    } else if head.starts_with(b"#") {
        Some(ExportFormat::Markdown)
    } else {
        None
    }
}
