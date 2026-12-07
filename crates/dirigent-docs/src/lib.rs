//! Document preview (P5 PFP1, ADR 0004): OOXML text (docx, xlsx, pptx) read from the archive with bounded sizes, and PDF
//! text and pages through the external poppler tools. The inputs are untrusted: every failure is a typed
//! [`DocsError`], and no code here runs macros, executes scripts, fetches over the network or writes outside its own
//! work directory.

pub mod convert;
pub mod error;
pub mod limits;
pub mod ooxml;
pub mod pdf;
mod xml;

use dirigent_types::platform::DocPreview;

pub use convert::Tools;
pub use error::DocsError;

/// Previews the document `data` whose extension is `ext` (case-insensitive). `tools` says which converters exist.
///
/// # Errors
///
/// [`DocsError::TooLarge`] above the input limit (checked before any parsing), [`DocsError::Unsupported`] for other
/// extensions, and the parser's or converter's own errors otherwise.
pub fn preview(data: &[u8], ext: &str, tools: &Tools) -> Result<DocPreview, DocsError> {
    let len = u64::try_from(data.len()).unwrap_or(u64::MAX);
    if len > limits::MAX_INPUT {
        return Err(DocsError::TooLarge);
    }
    match ext.to_ascii_lowercase().as_str() {
        "docx" | "xlsx" | "pptx" => ooxml::preview(data),
        "pdf" => pdf::preview(data, tools),
        _ => Err(DocsError::Unsupported),
    }
}
