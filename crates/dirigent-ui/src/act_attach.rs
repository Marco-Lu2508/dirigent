//! Attachment actions: encode upload headers, upload picked files and text, and manage the draft tray.
//!
//! The header builder and the tray rules are pure and tested natively. Uploads go through `api::post_bytes`.

use dirigent_protocol::{ATTACHMENT_FILENAME_HEADER, ATTACHMENT_KIND_HEADER};
use dirigent_types::{AttachmentKind, AttachmentMeta};

use crate::api::post_bytes;

/// Upload state of one row of the tray.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The bytes are on their way.
    Uploading,
    /// The server accepted the file.
    Done(AttachmentMeta),
    /// The upload failed; the text is for the user.
    Failed(String),
}

/// One file in the tray, from pick until it leaves the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Stable key so rows can be removed.
    pub key: u64,
    /// File name as picked.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Upload state.
    pub status: Status,
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encodes a file name for the upload header: UTF-8 bytes, unreserved characters kept.
#[must_use]
pub fn encode_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0F)]));
        }
    }
    out
}

/// Headers of an upload. The kind header is sent only for terminal output; the server decides every other kind.
#[must_use]
pub fn upload_headers(name: &str, kind: AttachmentKind) -> Vec<(&'static str, String)> {
    let mut headers = vec![(ATTACHMENT_FILENAME_HEADER, encode_name(name))];
    if kind == AttachmentKind::TerminalOutput {
        headers.push((ATTACHMENT_KIND_HEADER, "terminal_output".to_owned()));
    }
    headers
}

/// Uploads one file's bytes. `kind` is sent only for terminal output.
///
/// # Errors
///
/// Returns the server's message, or a transport message, when the upload fails.
pub async fn upload_bytes(
    csrf: &str,
    name: &str,
    kind: AttachmentKind,
    bytes: &[u8],
) -> Result<AttachmentMeta, String> {
    let headers = upload_headers(name, kind);
    let borrowed: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
    post_bytes(dirigent_protocol::routes::ATTACHMENT_UPLOAD, Some(csrf), &borrowed, bytes)
        .await
        .map_err(|err| err.message)
}

/// Uploads a text attachment, as CV-23 does for script output.
///
/// # Errors
///
/// Returns an error when the server rejects the upload or the browser cannot send it.
#[allow(dead_code)] // CV-23 (script output) calls this; CV-20 only defines it.
pub async fn upload_text(
    csrf: &str,
    name: &str,
    text: &str,
    kind: AttachmentKind,
) -> Result<AttachmentMeta, String> {
    upload_bytes(csrf, name, kind, text.as_bytes()).await
}

/// A key larger than every key in `entries`, so rows keep their identity after removals.
#[must_use]
pub fn next_key(entries: &[Entry]) -> u64 {
    entries.iter().map(|entry| entry.key).max().map_or(0, |max| max + 1)
}

/// Removes the entry with `key`; returns whether one was removed.
pub fn remove_entry(entries: &mut Vec<Entry>, key: u64) -> bool {
    let before = entries.len();
    entries.retain(|entry| entry.key != key);
    entries.len() != before
}

/// Marks entry `key` done with the server's metadata.
pub fn finish_entry(entries: &mut [Entry], key: u64, result: Result<AttachmentMeta, String>) {
    if let Some(entry) = entries.iter_mut().find(|entry| entry.key == key) {
        entry.status = match result {
            Ok(meta) => Status::Done(meta),
            Err(message) => Status::Failed(message),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_is_percent_encoded_utf8() {
        assert_eq!(encode_name("a b.txt"), "a%20b.txt");
        assert_eq!(encode_name("Übung.md"), "%C3%9Cbung.md");
        assert_eq!(encode_name("safe-_.~"), "safe-_.~");
    }

    #[test]
    fn kind_header_only_for_terminal_output() {
        let text = upload_headers("a.txt", AttachmentKind::Text);
        assert_eq!(text.len(), 1);
        let term = upload_headers("run.log", AttachmentKind::TerminalOutput);
        assert_eq!(term.len(), 2);
        assert_eq!(term[1], (ATTACHMENT_KIND_HEADER, "terminal_output".to_owned()));
    }

    #[test]
    fn remove_and_finish() {
        let mut list = vec![Entry { key: 0, name: "a".into(), size: 1, status: Status::Uploading }];
        finish_entry(&mut list, 0, Err("nope".into()));
        assert_eq!(list[0].status, Status::Failed("nope".into()));
        assert!(remove_entry(&mut list, 0));
        assert!(!remove_entry(&mut list, 0));
        assert_eq!(next_key(&list), 0);
    }
}
