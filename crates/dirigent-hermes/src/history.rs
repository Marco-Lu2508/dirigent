//! Hermes history over the gateway: the stored-session listing (`session.list`, scope `stored`) and the stored
//! transcript (`session.transcript`) of a remote Hermes, both mapped onto Dirigent's transcript model.
//!
//! The local `state.db` of a Hermes on this machine is read by `dirigent-history` (`sources::hermes`, HI-H16). A
//! remote Hermes has no file to read, so its rows arrive as the gateway's display projection: the rows Hermes
//! itself shows when a session is resumed (ancestors of a compression lineage first, compacted rows kept, model-only
//! and duplicate rows already dropped). [`map_stored_transcript`] turns those rows into items; the fixtures in
//! `tests/fixtures/history` are produced by Hermes' own persistence code (`scripts/hermes-fixtures`).

mod map;
mod tools;

use serde_json::json;

use crate::gateway::{SessionListPage, SessionRow, StoredTranscriptPage, StoredTranscriptRow};
use crate::{GatewayClient, RpcError};
pub use map::map_stored_transcript;

/// Rows per `session.transcript` page asked for.
const PAGE_ROWS: u32 = 100;
/// Pages read at most from one listing or transcript: a gateway that never ends its cursor cannot loop us.
const MAX_PAGES: usize = 5_000;

/// How a session relates to the one it came from. A stored listing over the gateway carries no parent, so its rows
/// are all [`Lineage::Root`]; the local reader derives the rest from `state.db`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lineage {
    /// Not derived from another session.
    Root,
    /// Continues a session that Hermes compressed.
    Compression,
    /// Branched from a session.
    Branch,
    /// Started by a reset of a session.
    Reset,
    /// A sub-agent run of a session.
    Subagent,
}

/// One stored Hermes session as the listing shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct HermesSessionSummary {
    /// Stable session id.
    pub id: String,
    /// Title, `None` when empty.
    pub title: Option<String>,
    /// Where the session came from: `acp`, `cli`, `cron`, a platform name...
    pub source: String,
    /// Start time in Unix seconds.
    pub started_at: f64,
    /// Last activity in Unix seconds.
    pub last_activity_at: Option<f64>,
    /// Working directory.
    pub cwd: Option<String>,
    /// Model.
    pub model: Option<String>,
    /// Number of stored messages.
    pub message_count: u64,
    /// The session this one derives from.
    pub parent_id: Option<String>,
    /// How it derives from the parent.
    pub lineage: Lineage,
    /// True when Dirigent can resume it (see [`is_resumable`]).
    pub resumable: bool,
}

/// What a stored transcript yields: the items and what could not be read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HermesTranscript {
    /// The items in display order.
    pub items: Vec<dirigent_types::TranscriptItem>,
    /// One line per row or page that was skipped or only partly understood.
    pub warnings: Vec<String>,
}

/// Only sessions that Hermes itself can load again are resumable: `local`, `cli`, `tui`, `desktop` and `acp`.
/// Messaging, cron and sub-agent sessions are read-only history (`docs/plans/P1-hermes.md` 3.3).
#[must_use]
pub fn is_resumable(source: &str, lineage: Lineage) -> bool {
    lineage != Lineage::Subagent && matches!(source, "local" | "cli" | "tui" | "desktop" | "acp")
}

/// The summary of one listing row. A row without an id is no session and gives `None`.
#[must_use]
pub fn summarize(row: &SessionRow) -> Option<HermesSessionSummary> {
    let id = if row.session_id.is_empty() { &row.id } else { &row.session_id };
    if id.is_empty() {
        return None;
    }
    let source = row.source.clone().unwrap_or_default();
    Some(HermesSessionSummary {
        id: id.clone(),
        title: Some(row.title.trim()).filter(|title| !title.is_empty()).map(str::to_owned),
        resumable: is_resumable(&source, Lineage::Root),
        source,
        started_at: row.started_at.unwrap_or_default(),
        last_activity_at: row.last_active_at,
        cwd: row.cwd.clone(),
        model: row.model.clone(),
        message_count: row.message_count,
        parent_id: None,
        lineage: Lineage::Root,
    })
}

/// Lists the stored sessions of the gateway's profile, newest first, following the cursor to the end.
///
/// # Errors
/// The gateway's refusal, a timeout, or an answer of the wrong shape.
pub async fn list_stored_sessions(client: &GatewayClient) -> Result<Vec<HermesSessionSummary>, RpcError> {
    let mut sessions: Vec<HermesSessionSummary> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let page: SessionListPage =
            client.call("session.list", json!({"scope": "stored", "cursor": cursor})).await?;
        sessions.extend(page.sessions.iter().filter_map(summarize));
        match page.next_cursor {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            _ => break,
        }
    }
    Ok(sessions)
}

/// Reads the whole stored transcript of `session_id`, page by page, and maps it. When the gateway answers that the
/// cursor no longer matched (`reset`), the rows read so far are dropped and the new page starts the transcript.
///
/// # Errors
/// The gateway's refusal, a timeout, or an answer of the wrong shape.
pub async fn stored_transcript(
    client: &GatewayClient,
    session_id: &str,
) -> Result<HermesTranscript, RpcError> {
    let mut rows: Vec<StoredTranscriptRow> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut notes = Vec::new();
    for _ in 0..MAX_PAGES {
        let params =
            json!({"session_id": session_id, "cursor": cursor, "limit": PAGE_ROWS, "order": "oldest"});
        let page: StoredTranscriptPage = client.call("session.transcript", params).await?;
        if page.reset && !rows.is_empty() {
            rows.clear();
            notes.push("the gateway restarted the transcript while it was read".to_owned());
        }
        if page.reset {
            // The new page starts the transcript; the cursor that asked for it no longer says anything.
            cursor = None;
        }
        rows.extend(page.rows);
        match page.next_cursor {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            Some(_) => {
                notes.push("the gateway repeated a cursor; the transcript may be cut short".to_owned());
                break;
            }
            None => break,
        }
    }
    let mut transcript = map_stored_transcript(&rows);
    notes.append(&mut transcript.warnings);
    transcript.warnings = notes;
    Ok(transcript)
}
