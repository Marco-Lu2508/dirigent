//! Not mounted in the UI yet: the settings pane that calls these is a later step, so the items are unused in the bin.
#![allow(dead_code)]
//! Client-side checks of the wallpaper upload form (P5 look, PFL8). These only give the user an early message: the
//! server re-checks everything (size, magic bytes, pixels) and is the authority.

use std::path::Path;

/// Largest file the form offers to upload, in bytes; the same value as the server's cap.
pub const FORM_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Why the form refuses a file before it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    /// The file is larger than [`FORM_MAX_BYTES`].
    TooLarge,
    /// The extension is not one of `png`, `jpg`, `jpeg` or `webp`, in any case.
    UnsupportedType,
}

/// Checks the name and size of a file chosen for upload. The extension is compared without case, the size as a
/// number, and nothing is read from the file itself.
///
/// # Errors
///
/// Returns [`FormError::TooLarge`] for a file over the cap, or [`FormError::UnsupportedType`] for another extension.
pub fn check_form(name: &str, size: u64) -> Result<(), FormError> {
    if size > FORM_MAX_BYTES {
        return Err(FormError::TooLarge);
    }
    let accepted = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ["png", "jpg", "jpeg", "webp"].iter().any(|ok| ext.eq_ignore_ascii_case(ok)));
    if accepted { Ok(()) } else { Err(FormError::UnsupportedType) }
}
