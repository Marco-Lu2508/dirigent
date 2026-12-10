//! Dir7 acceptance tests: the pure logic of the session checkpoints section, run natively. The logic module is
//! included by path, as `personal_view.rs` does. The Leptos view is wasm32-only and not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/checkpoints/logic.rs"]
mod logic;

use dirigent_protocol::api::{CheckpointInfo, CheckpointRollbackResponse};
use dirigent_types::SessionId;
use logic::{
    applies_to, empty_text, format_stamp, list_session, no_session_text, rollback_message, row_detail,
    row_title,
};

fn checkpoint(id: &str, label: &str, created_at_ms: i64, file_count: u64) -> CheckpointInfo {
    CheckpointInfo {
        id: id.to_owned(),
        session_id: SessionId::new("s1"),
        label: label.to_owned(),
        created_at_ms,
        file_count,
    }
}

#[test]
fn list_session_follows_the_open_session_only() {
    assert_eq!(list_session(None), None);
    assert_eq!(list_session(Some(&SessionId::new("s1"))), Some(SessionId::new("s1")));
}

#[test]
fn a_late_answer_for_a_left_session_does_not_apply() {
    let requested = SessionId::new("s1");
    assert!(applies_to(Some(&SessionId::new("s1")), &requested));
    assert!(!applies_to(Some(&SessionId::new("s2")), &requested));
    assert!(!applies_to(None, &requested));
}

#[test]
fn row_title_falls_back_to_the_id_without_a_label() {
    assert_eq!(row_title(&checkpoint("cp-1", "fix the parser", 0, 3)), "fix the parser");
    assert_eq!(row_title(&checkpoint("cp-1", "  ", 0, 3)), "cp-1");
}

#[test]
fn row_detail_names_files_and_id() {
    assert_eq!(row_detail(&checkpoint("cp-1", "x", 0, 1)), "1 file · cp-1");
    assert_eq!(row_detail(&checkpoint("cp-2", "x", 0, 7)), "7 files · cp-2");
}

#[test]
fn rollback_message_reports_the_server_counts() {
    let response =
        CheckpointRollbackResponse { checkpoint_id: "cp-1".to_owned(), restored_files: 4, removed_files: 2 };
    assert_eq!(rollback_message(&response), "Rolled back to cp-1: 4 file(s) restored, 2 file(s) removed.");
}

#[test]
fn stamp_is_utc_and_handles_day_boundaries() {
    assert_eq!(format_stamp(0), "1970-01-01 00:00:00");
    assert_eq!(format_stamp(86_400_000), "1970-01-02 00:00:00");
    // 2024-02-29 12:34:56 UTC (leap day).
    assert_eq!(format_stamp(1_709_210_096_000), "2024-02-29 12:34:56");
    assert_eq!(format_stamp(-1), "1969-12-31 23:59:59");
}

#[test]
fn empty_texts_are_honest() {
    assert!(empty_text().contains("No checkpoints"));
    assert!(no_session_text().contains("Open a session"));
}
