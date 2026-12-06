//! Decides how the browser treats a file, from its size, its extension and the first bytes of its content.

use std::path::Path;

use dirigent_types::FileKind;

/// Bytes read from the start of a file for content sniffing.
pub(crate) const SNIFF_LEN: usize = 8 * 1024;

/// Files above this size are download only (the open limit of D9).
pub(crate) const TOO_LARGE_BYTES: u64 = 10 * 1024 * 1024;

/// The kind of a file, decided by the server.
///
/// `first_bytes` is the start of the content (at most [`SNIFF_LEN`] bytes are used), `size` the size on disk and
/// `ext` the extension without the dot (compared case-insensitively). A file above [`TOO_LARGE_BYTES`] is
/// `TooLarge` whatever its content. An image, PDF or SVG is never previewed unless its magic bytes agree with its
/// extension; SVG is always `Binary`. Text is a NUL-free head that is valid UTF-8 (a UTF-8 BOM is accepted).
/// `path` is not consulted: the extension is taken from `ext`, so callers pass the same name they list.
#[must_use]
pub fn kind_of(_path: &Path, first_bytes: &[u8], size: u64, ext: &str) -> FileKind {
    if size > TOO_LARGE_BYTES {
        return FileKind::TooLarge;
    }
    let head = &first_bytes[..first_bytes.len().min(SNIFF_LEN)];
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "svg" => FileKind::Binary,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif" => {
            if image_magic_matches(&ext, head) {
                FileKind::Image
            } else {
                FileKind::Binary
            }
        }
        "pdf" => {
            if head.starts_with(b"%PDF-") {
                FileKind::Pdf
            } else {
                FileKind::Binary
            }
        }
        "docx" | "xlsx" | "pptx" | "doc" | "xls" | "ppt" | "odt" | "ods" | "odp" => FileKind::Office,
        "md" | "markdown" if is_text(head) => FileKind::Markdown,
        _ if is_text(head) => FileKind::Text,
        _ => FileKind::Binary,
    }
}

/// `true` when the magic bytes of `head` are those of the image format named by `ext` (lowercase).
fn image_magic_matches(ext: &str, head: &[u8]) -> bool {
    match ext {
        "png" => head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "jpg" | "jpeg" => head.starts_with(&[0xFF, 0xD8, 0xFF]),
        "gif" => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
        "webp" => head.get(0..4) == Some(b"RIFF") && head.get(8..12) == Some(b"WEBP"),
        "bmp" => head.starts_with(b"BM"),
        "avif" => head.get(4..8) == Some(b"ftyp") && matches!(head.get(8..12), Some(b"avif" | b"avis")),
        _ => false,
    }
}

/// `true` when `head` holds no NUL byte and is valid UTF-8.
///
/// A head cut at [`SNIFF_LEN`] may end inside a multi-byte sequence; that truncated tail is accepted.
fn is_text(head: &[u8]) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(err) => err.error_len().is_none() && head.len() == SNIFF_LEN,
    }
}
