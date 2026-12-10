//! Pure logic of the session checkpoints section (Dir7): which session the list belongs to, the row text of one
//! checkpoint and the feedback after a rollback. No DOM here; `tests/checkpoints_view.rs` runs it natively.
//!
//! The server (`dirigent-server/src/checkpoints.rs`) is the authority: a checkpoint is a workspace snapshot taken
//! before a mutating turn, and rollback restores it. This module only formats what the server sent.

use dirigent_protocol::api::{CheckpointInfo, CheckpointRollbackResponse};
use dirigent_types::SessionId;

/// The session a checkpoint list is loaded for: the currently open session, or `None` when no session is open
/// (the honest empty state; the UI must not invent a session to list checkpoints for).
#[must_use]
pub fn list_session(open: Option<&SessionId>) -> Option<SessionId> {
    open.cloned()
}

/// Whether a list request for `requested` may still be applied: only while that session is still the open one,
/// so a slow answer for a session the user already left cannot overwrite the new session's list.
#[must_use]
pub fn applies_to(open: Option<&SessionId>, requested: &SessionId) -> bool {
    open == Some(requested)
}

/// The row title of one checkpoint: its label (the prompt the snapshot precedes), falling back to the id when the
/// server stored an empty label.
#[must_use]
pub fn row_title(checkpoint: &CheckpointInfo) -> String {
    let label = checkpoint.label.trim();
    if label.is_empty() { checkpoint.id.clone() } else { label.to_owned() }
}

/// The row detail of one checkpoint: file count and snapshot id, so two rows with the same label stay apart.
#[must_use]
pub fn row_detail(checkpoint: &CheckpointInfo) -> String {
    let files = checkpoint.file_count;
    let noun = if files == 1 { "file" } else { "files" };
    format!("{files} {noun} · {}", checkpoint.id)
}

/// The feedback shown after a successful rollback, from the server's own counts.
#[must_use]
pub fn rollback_message(response: &CheckpointRollbackResponse) -> String {
    format!(
        "Rolled back to {}: {} file(s) restored, {} file(s) removed.",
        response.checkpoint_id, response.restored_files, response.removed_files
    )
}

/// The empty-list text for a session without checkpoints.
#[must_use]
pub fn empty_text() -> &'static str {
    "No checkpoints for this session yet. A checkpoint is taken before a mutating agent turn."
}

/// UTC stamp (`yyyy-MM-dd HH:mm:ss`) of a milliseconds-since-epoch value, computed without a date library; the
/// civil-from-days conversion is the standard proleptic Gregorian algorithm.
#[must_use]
pub fn format_stamp(created_at_ms: i64) -> String {
    let day_ms = 86_400_000_i64;
    let days = created_at_ms.div_euclid(day_ms);
    let within = created_at_ms.rem_euclid(day_ms);
    let hours = within / 3_600_000;
    let minutes = (within / 60_000) % 60;
    let seconds = (within / 1_000) % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02} {hours:02}:{minutes:02}:{seconds:02}")
}

/// The text when no session is open.
#[must_use]
pub fn no_session_text() -> &'static str {
    "Open a session to see its checkpoints."
}
