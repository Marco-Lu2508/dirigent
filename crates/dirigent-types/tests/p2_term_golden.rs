//! Acceptance test 2 of TERM0 (P2 plan `P2-term-tasks-1.md`): the wire form of the terminal and log types matches the
//! committed golden files byte for byte. Golden files live in `tests/golden_term/`; the list below names every file.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Decodes `text` into `T`, re-serialises it pretty-printed with a final newline and compares the bytes.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

/// Test 2: each golden file decodes and re-serialises to the same bytes.
#[test]
fn term_frame_matches_golden() {
    check::<TermFrame>("term_frame.json", include_str!("golden_term/term_frame.json"));
}

#[test]
fn term_snapshot_matches_golden() {
    check::<TermSnapshot>("term_snapshot.json", include_str!("golden_term/term_snapshot.json"));
}

#[test]
fn cell_run_rgb_matches_golden() {
    check::<CellRun>("cell_run_rgb.json", include_str!("golden_term/cell_run_rgb.json"));
}

#[test]
fn terminal_info_matches_golden() {
    check::<TerminalInfo>("terminal_info.json", include_str!("golden_term/terminal_info.json"));
}

#[test]
fn log_entry_matches_golden() {
    check::<LogEntry>("log_entry.json", include_str!("golden_term/log_entry.json"));
}

#[test]
fn layout_state_matches_golden() {
    check::<LayoutState>("layout_state.json", include_str!("golden_term/layout_state.json"));
}

#[test]
fn layout_state_nested_matches_golden() {
    check::<LayoutState>("layout_state_nested.json", include_str!("golden_term/layout_state_nested.json"));
}

#[test]
fn attach_excerpt_matches_golden() {
    check::<AttachExcerpt>("attach_excerpt.json", include_str!("golden_term/attach_excerpt.json"));
}

#[test]
fn terminal_event_frame_matches_golden() {
    check::<TerminalEvent>(
        "terminal_event_frame.json",
        include_str!("golden_term/terminal_event_frame.json"),
    );
}

/// TERMW2: a script run carries the id of its terminal; a run without one omits the field.
#[test]
fn script_run_matches_golden() {
    check::<ScriptRun>("script_run.json", include_str!("golden_term/script_run.json"));
    let with: ScriptRun = serde_json::from_str(include_str!("golden_term/script_run.json")).expect("decodes");
    assert_eq!(with.terminal_id, Some(TerminalId::new("t1")));
}

#[test]
fn script_run_without_terminal_matches_golden() {
    let text = include_str!("golden_term/script_run_no_terminal.json");
    check::<ScriptRun>("script_run_no_terminal.json", text);
    assert!(!text.contains("terminal_id"), "an absent terminal id is skipped on the wire");
    let run: ScriptRun = serde_json::from_str(text).expect("decodes");
    assert_eq!(run.terminal_id, None);
}

/// Every file in `tests/golden_term/` is named by one of the tests above.
#[test]
fn every_golden_file_is_covered() {
    const COVERED: &[&str] = &[
        "term_frame.json",
        "term_snapshot.json",
        "cell_run_rgb.json",
        "terminal_info.json",
        "log_entry.json",
        "layout_state.json",
        "layout_state_nested.json",
        "attach_excerpt.json",
        "terminal_event_frame.json",
        "script_run.json",
        "script_run_no_terminal.json",
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_term");
    let mut found: Vec<String> = std::fs::read_dir(&dir)
        .expect("read golden_term")
        .map(|entry| entry.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    let mut expected: Vec<String> = COVERED.iter().map(|s| (*s).to_owned()).collect();
    expected.sort();
    assert_eq!(found, expected);
}
