//! Attachments of prompts (CV-13): upload with a sniffed type and limits, serving the bytes, resolving them into
//! driver input, linking them to sessions and garbage collection. The bytes live under
//! `<data dir>/attachments/<sha256[0..2]>/<sha256>`; the rows live in the store (CV-09).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use axum::routing::{get, post};
use dirigent_protocol::api::ErrorCode;
use dirigent_protocol::{ATTACHMENT_FILENAME_HEADER, ATTACHMENT_KIND_HEADER, routes};
use dirigent_store::AttachmentRecord;
use dirigent_types::{
    AgentCapabilities, AttachmentId, AttachmentKind, AttachmentMeta, PromptAttachment, SessionId,
};
use sha2::{Digest, Sha256};

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::now_ms;

/// Body limit of the upload route. The real limits come from the settings and are checked after reading.
const UPLOAD_BODY_LIMIT: usize = 51 * 1024 * 1024;
/// Longest file name kept, in characters.
const MAX_NAME_CHARS: usize = 120;
/// An unreferenced attachment is collected once it is older than this.
const GC_AFTER_MS: i64 = 24 * 60 * 60 * 1000;
/// How often the garbage collection runs; the first run is at startup.
const GC_INTERVAL: Duration = Duration::from_hours(1);
/// MIME type of every text attachment, served with its charset.
const TEXT_MIME: &str = "text/plain; charset=utf-8";
/// Sentence for an image sent to an agent that cannot take images.
const NO_IMAGES: &str = "This agent does not accept images.";

/// Resolves the attachment ids of a prompt into their bytes, checked against the limits and what the agent accepts.
/// The bytes are read on the blocking pool.
///
/// # Errors
///
/// `BadRequest` (400) for too many attachments or a total above the message limit, `NotFound` (404) for an unknown
/// id, `Unsupported` (422) for an image when the agent cannot take images, `Internal` when a stored file cannot be read.
pub async fn resolve(
    state: &AppState,
    ids: &[AttachmentId],
    caps: &AgentCapabilities,
) -> Result<Vec<PromptAttachment>, HttpError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let limits = state.settings.get().attachments.clone();
    if ids.len() > usize::try_from(limits.max_per_message).unwrap_or(usize::MAX) {
        return Err(bad_request("too many attachments in one message"));
    }
    let mut records = Vec::with_capacity(ids.len());
    let mut total = 0u64;
    for id in ids {
        let record = state.store.attachment_get(id)?.ok_or_else(not_found)?;
        total = total.saturating_add(record.meta.size);
        records.push(record);
    }
    if total > limits.max_total_bytes {
        return Err(bad_request("the attachments are larger than the message limit"));
    }
    if !caps.image_prompts && records.iter().any(|r| r.meta.kind == AttachmentKind::Image) {
        return Err(HttpError::new(ErrorCode::Unsupported, NO_IMAGES));
    }
    let paths: Vec<PathBuf> = records
        .iter()
        .map(|record| content_path(&state.config.data_dir, &record.sha256).ok_or_else(HttpError::internal))
        .collect::<Result<_, _>>()?;
    let data = tokio::task::spawn_blocking(move || {
        paths.iter().map(std::fs::read).collect::<std::io::Result<Vec<Vec<u8>>>>()
    })
    .await
    .map_err(|_| HttpError::internal())?
    .map_err(|_| HttpError::internal())?;
    Ok(records
        .into_iter()
        .zip(data)
        .map(|(record, bytes)| PromptAttachment { meta: record.meta, data: Arc::new(bytes) })
        .collect())
}

/// Records that the attachments were sent with a prompt of the session. Idempotent.
///
/// # Errors
///
/// `NotFound` for an unknown session or attachment, `Internal` on store failures.
pub fn link_to_session(state: &AppState, id: &SessionId, ids: &[AttachmentId]) -> Result<(), HttpError> {
    if ids.is_empty() {
        return Ok(());
    }
    state.store.attachment_link(ids, id).map_err(HttpError::from)
}

/// Deletes the files of the given hashes that no attachment row names any more. Hashes that are not SHA-256 hex
/// strings are ignored, so a stored value can never point outside the attachment directory.
pub fn remove_files(state: &AppState, hashes: Vec<String>) {
    for sha256 in hashes {
        if state.store.attachment_sha_in_use(&sha256).unwrap_or(true) {
            continue;
        }
        let Some(path) = content_path(&state.config.data_dir, &sha256) else { continue };
        match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(error = %err, "could not delete an attachment file");
            }
            _ => {}
        }
    }
}

/// Removes the attachment rows older than 24 hours that no session links to, then their files that no row names any
/// more. `now` is the clock in milliseconds since the Unix epoch. Returns the number of files it removed from the list.
///
/// # Errors
///
/// `Internal` when the store cannot be read or written.
pub fn collect_garbage(state: &AppState, now: i64) -> Result<usize, HttpError> {
    let orphans = state.store.attachment_gc(now.saturating_sub(GC_AFTER_MS))?;
    let count = orphans.len();
    remove_files(state, orphans);
    Ok(count)
}

/// Starts the background garbage collection of attachments. Called once when the router is built. It runs at
/// startup and then hourly, and stops once the server state is dropped.
pub fn spawn_background(state: &AppState) {
    let weak = state.downgrade();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(GC_INTERVAL);
        loop {
            ticker.tick().await;
            let Some(parts) = weak.upgrade() else { return };
            let state = AppState::from_parts(parts);
            if let Err(err) = collect_garbage(&state, now_ms()) {
                tracing::warn!(error = ?err, "attachment garbage collection failed");
            }
        }
    });
}

/// The attachment routes: upload with its own body limit, and the bytes of one attachment.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::ATTACHMENT_UPLOAD, post(upload).layer(DefaultBodyLimit::max(UPLOAD_BODY_LIMIT)))
        .route(routes::ATTACHMENT_GET, get(get_attachment))
}

/// The error for an unknown attachment.
fn not_found() -> HttpError {
    HttpError::new(ErrorCode::NotFound, "attachment not found")
}

/// A 400 with a fixed sentence.
fn bad_request(message: &str) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// `POST attachments/upload`: stores the raw body after sniffing its content and checking the limits.
///
/// # Errors
///
/// `BadRequest` (400) for an empty, unsupported, oversized or mistyped file.
pub async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<AttachmentMeta>, HttpError> {
    let limits = state.settings.get().attachments.clone();
    let name = file_name(headers.get(ATTACHMENT_FILENAME_HEADER).and_then(|v| v.to_str().ok()));
    let terminal =
        headers.get(ATTACHMENT_KIND_HEADER).and_then(|v| v.to_str().ok()) == Some("terminal_output");
    let (kind, mime) = sniff(&body, terminal)?;
    let size = u64::try_from(body.len()).unwrap_or(u64::MAX);
    let limit = if kind == AttachmentKind::Image { limits.max_image_bytes } else { limits.max_text_bytes };
    if size > limit {
        return Err(bad_request("the file is larger than the limit for its type"));
    }

    let sha256 = sha256_hex(&body);
    let root = state.config.data_dir.clone();
    let hash = sha256.clone();
    tokio::task::spawn_blocking(move || store_bytes(&root, &hash, &body))
        .await
        .map_err(|_| HttpError::internal())?
        .map_err(|_| HttpError::internal())?;

    let meta = AttachmentMeta {
        id: AttachmentId::new(uuid::Uuid::now_v7().to_string()),
        name,
        mime: mime.to_owned(),
        kind,
        size,
    };
    state.store.attachment_insert(&AttachmentRecord {
        meta: meta.clone(),
        sha256,
        created_at_ms: now_ms(),
    })?;
    Ok(Json(meta))
}

/// `GET attachments/{id}`: the stored bytes. Images are served inline with their sniffed type; text is served as
/// `text/plain` for download. Every response is `nosniff` and immutable, with the content hash as its `ETag`.
///
/// # Errors
///
/// `NotFound` (404) for an unknown id or a missing file.
pub async fn get_attachment(
    State(state): State<AppState>,
    UrlPath(id): UrlPath<String>,
) -> Result<Response, HttpError> {
    let record = state.store.attachment_get(&AttachmentId::new(id))?.ok_or_else(not_found)?;
    let path = content_path(&state.config.data_dir, &record.sha256).ok_or_else(HttpError::internal)?;
    let data = match tokio::task::spawn_blocking(move || std::fs::read(path))
        .await
        .map_err(|_| HttpError::internal())?
    {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(not_found()),
        Err(_) => return Err(HttpError::internal()),
    };
    let (content_type, disposition) = if record.meta.kind == AttachmentKind::Image {
        (record.meta.mime.clone(), "inline")
    } else {
        (TEXT_MIME.to_owned(), "attachment")
    };
    let etag = format!("\"{}\"", record.sha256);
    let mut response = Response::new(Body::from(data));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, header_value(&content_type)?);
    headers.insert(header::CONTENT_DISPOSITION, HeaderValue::from_static(disposition));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=31536000, immutable"));
    headers.insert(header::ETAG, header_value(&etag)?);
    Ok(response)
}

/// Decides what a body is from its bytes, never from the declared type. `terminal` marks script output, which must
/// be text.
///
/// # Errors
///
/// `BadRequest` for an empty body, an unknown type, a NUL byte, invalid UTF-8, or an image sent as terminal output.
pub fn sniff(bytes: &[u8], terminal: bool) -> Result<(AttachmentKind, &'static str), HttpError> {
    if bytes.is_empty() {
        return Err(bad_request("the file is empty"));
    }
    if let Some(mime) = image_mime(bytes) {
        if terminal {
            return Err(bad_request("terminal output must be text"));
        }
        return Ok((AttachmentKind::Image, mime));
    }
    if bytes.contains(&0) || std::str::from_utf8(bytes).is_err() {
        return Err(bad_request("unsupported file type"));
    }
    let kind = if terminal { AttachmentKind::TerminalOutput } else { AttachmentKind::Text };
    Ok((kind, "text/plain"))
}

/// The MIME type of a PNG, JPEG, GIF or WebP image by its magic bytes.
fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// The file name kept from the upload header: percent-decoded, directories stripped, control characters removed,
/// at most [`MAX_NAME_CHARS`] characters, `file` when nothing is left.
fn file_name(raw: Option<&str>) -> String {
    let decoded = percent_decode(raw.unwrap_or_default());
    let base = decoded.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect();
    if clean.is_empty() || clean == "." || clean == ".." { "file".to_owned() } else { clean }
}

/// Decodes `%XX` escapes as UTF-8 bytes; a malformed escape is kept as written.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(byte) = percent_escape(&bytes[i..]) {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The byte of a `%XX` escape at the start of `rest`, or `None` when `rest` does not start with a valid escape.
fn percent_escape(rest: &[u8]) -> Option<u8> {
    match rest {
        [b'%', hi, lo, ..] => Some(hex_digit(*hi)? * 16 + hex_digit(*lo)?),
        _ => None,
    }
}

/// The value of one hexadecimal digit.
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// SHA-256 of the bytes as lowercase hex.
fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Where the bytes of a hash live. `None` unless the hash is 64 lowercase hex digits, so a stored value can never
/// point outside the attachment directory.
#[must_use]
pub fn content_path(root: &Path, sha256: &str) -> Option<PathBuf> {
    let valid =
        sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    valid.then(|| root.join("attachments").join(&sha256[..2]).join(sha256))
}

/// Writes the bytes to a temporary file and renames it into place. Bytes already stored are left alone.
fn store_bytes(root: &Path, sha256: &str, data: &[u8]) -> std::io::Result<()> {
    let path = content_path(root, sha256).ok_or_else(|| std::io::Error::other("invalid content hash"))?;
    if path.exists() {
        return Ok(());
    }
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no parent directory"))?;
    std::fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".{sha256}.{}.tmp", uuid::Uuid::now_v7()));
    std::fs::write(&temp, data)?;
    std::fs::rename(&temp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

/// A header value from a string we built ourselves.
fn header_value(value: &str) -> Result<HeaderValue, HttpError> {
    HeaderValue::from_str(value).map_err(|_| HttpError::internal())
}
