//! Attachment actions. Uploads arrive with CV-20; until then `upload_text` reports that it cannot upload.

use dirigent_types::{AttachmentKind, AttachmentMeta};

/// Uploads a text attachment, as CV-23 does for script output. Answers `Err` until CV-20 lands.
///
/// # Errors
///
/// Always returns an error until attachment uploads are implemented.
#[allow(dead_code)] // Called by CV-23; CV-20 replaces the body.
pub fn upload_text(name: &str, text: &str, kind: AttachmentKind) -> Result<AttachmentMeta, String> {
    let _ = (name, text, kind);
    Err("attachment uploads are not available yet".to_owned())
}
