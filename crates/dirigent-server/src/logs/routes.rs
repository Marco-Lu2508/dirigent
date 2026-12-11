//! Log routes (P2 TERM10): `LOG_QUERY`, `LOG_CLEAR` and `LOG_DOWNLOAD`. Every route sits behind the session guard.
//!
//! Stored entries were redacted on entry. The download pass redacts again, which is cheap and covers future writers.

use std::collections::BTreeMap;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Json, Router};
use dirigent_protocol::api::{ErrorCode, LogPage};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_redact::{SecretSet, redact_field, redact_text};
use dirigent_store::AuthSession;
use dirigent_types::{LogEntry, LogLevel};
use serde::Deserialize;

use crate::app::AppState;
use crate::auth::constant_time_eq;
use crate::error::HttpError;
use crate::logs::scrub_token_query;
use crate::sessions::now_ms;

/// Page size when `limit` is absent.
const DEFAULT_LIMIT: u32 = 200;

/// Largest page a client may ask for.
const MAX_LIMIT: u32 = 500;

/// Longest accepted `q`, in bytes.
const MAX_QUERY_BYTES: usize = 256;

/// Query string of `GET /api/v1/logs`. `limit` is optional here so that an absent value and `0` stay distinct.
#[derive(Debug, Deserialize)]
pub struct QueryParams {
    /// Case-insensitive substring of the message or a field value; empty matches everything.
    #[serde(default)]
    q: String,
    /// Only entries at this level or more severe.
    level: Option<LogLevel>,
    /// Only entries with a sequence number greater than this.
    since: Option<u64>,
    /// Page size, 1 to 500.
    limit: Option<u32>,
}

/// `GET /api/v1/logs`: one page of entries, oldest first. `next` is the sequence number to pass as `since` for the
/// following page; it is absent on the last page.
///
/// # Errors
///
/// `BadRequest` when `limit` is outside 1..=500 or `q` is longer than 256 bytes.
pub async fn query(
    State(state): State<AppState>,
    Query(params): Query<QueryParams>,
) -> Result<Json<LogPage>, HttpError> {
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(HttpError::new(ErrorCode::BadRequest, "limit must be between 1 and 500"));
    }
    if params.q.len() > MAX_QUERY_BYTES {
        return Err(HttpError::new(ErrorCode::BadRequest, "q is longer than 256 bytes"));
    }
    let needle = params.q.to_lowercase();
    let level = params.level;
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    // One extra entry tells whether a further page exists.
    let mut entries = state.logs.ring.scan_after(params.since.unwrap_or(0), limit_usize + 1, |entry| {
        level.is_none_or(|max| entry.level <= max) && matches_text(entry, &needle)
    });
    let next = if entries.len() > limit_usize {
        entries.truncate(limit_usize);
        entries.last().map(|entry| entry.seq)
    } else {
        None
    };
    Ok(Json(LogPage { entries, next }))
}

/// Whether the message or a field value contains `needle` (already lowercase). An empty needle matches everything.
fn matches_text(entry: &LogEntry, needle: &str) -> bool {
    needle.is_empty()
        || entry.message.to_lowercase().contains(needle)
        || entry.fields.values().any(|value| value.to_lowercase().contains(needle))
}

/// `DELETE /api/v1/logs`: empties the ring and the file sink, then stores one `info` audit entry naming the session.
/// The audit line carries a prefix of the session's token hash, never the cookie value.
///
/// # Errors
///
/// `Forbidden` when the CSRF header is missing or wrong; `Internal` when the file sink cannot be cleared (the ring is
/// cleared and the audit line is still written).
pub async fn clear(
    State(state): State<AppState>,
    Extension(session): Extension<AuthSession>,
    headers: HeaderMap,
) -> Result<StatusCode, HttpError> {
    // The guard checks CSRF on POST only; this route is DELETE, so the check happens here.
    let supplied = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if supplied.is_empty() || !constant_time_eq(supplied, &session.csrf_token) {
        return Err(HttpError::new(ErrorCode::Forbidden, "missing or invalid CSRF token"));
    }
    state.logs.ring.clear();
    let file_result = state.logs.file.as_ref().map(|file| file.clear());
    let session_id: String = session.token_hash.chars().take(12).collect();
    let audit = state.logs.ring.push_with(|seq| LogEntry {
        seq,
        time_ms: now_ms(),
        level: LogLevel::Info,
        target: module_path!().to_owned(),
        message: format!("logs cleared by {session_id}"),
        fields: BTreeMap::new(),
    });
    if let Some(file) = &state.logs.file {
        file.write(&audit);
    }
    match file_result {
        Some(Err(err)) => {
            tracing::error!(kind = ?err.kind(), "could not clear the log file");
            Err(HttpError::internal())
        }
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

/// `GET /api/v1/logs/download`: every entry in the ring as JSON lines, redacted again on the way out.
///
/// # Errors
///
/// Fails only if an entry cannot be encoded, which the protocol types rule out; the error is `Internal`.
pub async fn download(State(state): State<AppState>) -> Result<Response, HttpError> {
    let entries = state.logs.ring.since(0, usize::MAX);
    // Gap (c): the exact-value set is empty because dirigent-server does not depend on dirigent-term. Value patterns
    // and key rules still apply.
    let secrets = SecretSet::new();
    let mut body = String::new();
    for entry in &entries {
        let safe = redact_entry(entry, &secrets);
        let line = serde_json::to_string(&safe).map_err(|_| HttpError::internal())?;
        body.push_str(&line);
        body.push('\n');
    }
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-ndjson"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

/// Redacts one entry again: the message against the exact secret set and the value patterns, each field by its key,
/// and every query-string token value scrubbed on the way out.
fn redact_entry(entry: &LogEntry, secrets: &SecretSet) -> LogEntry {
    LogEntry {
        seq: entry.seq,
        time_ms: entry.time_ms,
        level: entry.level,
        target: entry.target.clone(),
        message: scrub_token_query(&redact_text(&entry.message, secrets)),
        fields: entry
            .fields
            .iter()
            .map(|(key, value)| (key.clone(), scrub_token_query(&redact_field(key, value))))
            .collect(),
    }
}

/// The log routes. They are merged into the guarded router.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::LOG_QUERY, get(query).delete(clear))
        .route(routes::LOG_DOWNLOAD, get(download))
}
