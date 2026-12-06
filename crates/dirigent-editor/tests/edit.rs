//! Acceptance tests for the ED3 edit commands, undo and redo.

use dirigent_editor::buffer::Buffer;
use dirigent_editor::edit::EditCommand;
use dirigent_editor::history::History;
use dirigent_editor::lines::Position;

fn pos(line: u32, col: u32) -> Position {
    Position { line, col }
}

fn insert(line: u32, col: u32, text: &str) -> EditCommand {
    EditCommand::Insert { at: pos(line, col), text: text.to_owned() }
}

#[test]
fn test1_insert_undo_redo_and_revision() {
    let mut buf = Buffer::from_text("hi");
    let mut h = History::new();
    h.apply(&mut buf, insert(0, 0, "ab"), 0).expect("insert");
    assert_eq!(buf.to_file_text(), "abhi");
    assert_eq!(buf.revision(), 1);
    h.undo(&mut buf).expect("undo");
    assert_eq!(buf.to_file_text(), "hi");
    assert_eq!(buf.revision(), 2);
    h.redo(&mut buf).expect("redo");
    assert_eq!(buf.to_file_text(), "abhi");
    assert_eq!(buf.revision(), 3);
}

#[test]
fn test2_fast_typing_on_one_line_undoes_in_one_step() {
    let mut buf = Buffer::from_text("");
    let mut h = History::new();
    for (i, t) in [0u64, 100, 200, 300, 400].into_iter().enumerate() {
        let col = u32::try_from(i).expect("small index");
        h.apply(&mut buf, insert(0, col, "a"), t).expect("insert");
    }
    assert_eq!(buf.to_file_text(), "aaaaa");
    assert_eq!(h.depth(), 1);
    h.undo(&mut buf).expect("undo");
    assert_eq!(buf.to_file_text(), "");
    assert_eq!(h.undo(&mut buf).expect("undo"), None);
}

#[test]
fn test3_inserts_600_ms_apart_undo_in_two_steps() {
    let mut buf = Buffer::from_text("");
    let mut h = History::new();
    h.apply(&mut buf, insert(0, 0, "a"), 0).expect("insert");
    h.apply(&mut buf, insert(0, 1, "b"), 600).expect("insert");
    assert_eq!(h.depth(), 2);
    h.undo(&mut buf).expect("undo");
    assert_eq!(buf.to_file_text(), "a");
    h.undo(&mut buf).expect("undo");
    assert_eq!(buf.to_file_text(), "");
}

#[test]
fn test4_replace_over_crlf_multiline_range_undoes_exactly() {
    let original = "a\r\nb\r\nc";
    let mut buf = Buffer::from_text(original);
    let mut h = History::new();
    let cmd = EditCommand::Replace { range: pos(0, 1)..pos(2, 0), text: "X".to_owned() };
    h.apply(&mut buf, cmd, 0).expect("replace");
    assert_eq!(buf.to_file_text(), "aXc");
    h.undo(&mut buf).expect("undo");
    assert_eq!(buf.to_file_text(), original);
    assert_eq!(buf.line_ending(), dirigent_types::editor::LineEnding::Crlf);
}

#[test]
fn test5_new_command_after_undo_clears_redo() {
    let mut buf = Buffer::from_text("");
    let mut h = History::new();
    h.apply(&mut buf, insert(0, 0, "a"), 0).expect("insert");
    h.undo(&mut buf).expect("undo");
    h.apply(&mut buf, insert(0, 0, "b"), 10_000).expect("insert");
    assert_eq!(h.redo(&mut buf).expect("redo"), None);
    assert_eq!(buf.to_file_text(), "b");
}

#[test]
fn test6_history_depth_limit_drops_oldest_step() {
    let mut buf = Buffer::from_text("");
    let mut h = History::new();
    // One second apart so no two commands merge into one step.
    for i in 0..=10_000u32 {
        h.apply(&mut buf, insert(0, i, "x"), u64::from(i) * 1_000).expect("insert");
    }
    assert_eq!(h.depth(), 10_000);
    h.undo(&mut buf).expect("undo");
    assert_eq!(buf.to_file_text().chars().count(), 10_000);
    for _ in 0..9_999 {
        h.undo(&mut buf).expect("undo");
    }
    // Command 1's step was dropped, so draining the stack stops at the state after command 1 (one char).
    assert_eq!(buf.to_file_text(), "x");
    assert_eq!(h.undo(&mut buf).expect("undo"), None);
}
