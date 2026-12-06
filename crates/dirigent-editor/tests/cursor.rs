//! Acceptance tests for the ED5 multi-cursor selections and editor actions.

use dirigent_editor::actions::EditorAction;
use dirigent_editor::buffer::Buffer;
use dirigent_editor::cursor::{CursorSet, Selection};
use dirigent_editor::lines::Position;

fn pos(line: u32, col: u32) -> Position {
    Position { line, col }
}

fn sel(a: (u32, u32), h: (u32, u32)) -> Selection {
    Selection { anchor: pos(a.0, a.1), head: pos(h.0, h.1) }
}

fn caret_set(points: &[(u32, u32)]) -> CursorSet {
    CursorSet::from_selections(points.iter().map(|&(l, c)| Selection::caret(pos(l, c))).collect())
}

#[test]
fn test1_add_below_adds_caret_and_stops_at_last_line() {
    let buf = Buffer::from_text("abcd\nefgh\nijkl");
    let mut set = CursorSet::with_caret(pos(1, 3));
    set.add_below(&buf);
    assert_eq!(set.selections(), &[Selection::caret(pos(1, 3)), Selection::caret(pos(2, 3))]);
    set.add_below(&buf);
    assert_eq!(set.selections().len(), 2, "add_below on the last line adds nothing");
}

#[test]
fn test2_add_below_clamps_column_to_short_line() {
    let buf = Buffer::from_text("abcdefghij\nxy");
    let mut set = CursorSet::with_caret(pos(0, 9));
    set.add_below(&buf);
    assert_eq!(set.selections()[1], Selection::caret(pos(1, 2)));
}

#[test]
fn test3_overlapping_selections_merge_on_normalise() {
    let mut set = CursorSet::from_selections(vec![sel((0, 0), (0, 4)), sel((0, 3), (0, 6))]);
    set.normalise();
    assert_eq!(set.selections(), &[sel((0, 0), (0, 6))]);
}

#[test]
fn test3b_add_below_merges_into_touching_selection() {
    // Caret at (0,2) gets a caret at (1,2) below; that caret touches the selection (1,0)-(1,2), so it merges.
    let buf = Buffer::from_text("abcdef\nghijkl");
    let mut set = CursorSet::from_selections(vec![Selection::caret(pos(0, 2)), sel((1, 0), (1, 2))]);
    set.add_below(&buf);
    assert_eq!(set.selections(), &[Selection::caret(pos(0, 2)), sel((1, 0), (1, 2))]);
}

#[test]
fn test4_typing_into_two_carets_advances_both() {
    let mut buf = Buffer::from_text("a\nb");
    let mut set = caret_set(&[(0, 0), (1, 0)]);
    set.insert_text(&mut buf, "x").expect("insert");
    assert_eq!(buf.to_file_text(), "xa\nxb");
    assert_eq!(set.selections(), &[Selection::caret(pos(0, 1)), Selection::caret(pos(1, 1))]);
}

#[test]
fn test4b_typing_on_one_line_shifts_later_caret() {
    let mut buf = Buffer::from_text("ab");
    let mut set = caret_set(&[(0, 0), (0, 1)]);
    set.insert_text(&mut buf, "x").expect("insert");
    assert_eq!(buf.to_file_text(), "xaxb");
    assert_eq!(set.selections(), &[Selection::caret(pos(0, 1)), Selection::caret(pos(0, 3))]);
}

#[test]
fn test5_select_next_occurrence_selects_then_wraps() {
    let buf = Buffer::from_text("foo bar foo");
    let mut set = CursorSet::with_caret(pos(0, 0));
    let first = set.select_next_occurrence(&buf, "foo").expect("second foo");
    assert_eq!(first.selection, sel((0, 8), (0, 11)));
    assert!(!first.wrapped);
    let second = set.select_next_occurrence(&buf, "foo").expect("wrap");
    assert_eq!(second.selection, sel((0, 0), (0, 3)));
    assert!(second.wrapped);
}

#[test]
fn test5b_select_next_occurrence_rejects_empty_and_missing_needle() {
    let buf = Buffer::from_text("foo bar");
    let mut set = CursorSet::with_caret(pos(0, 0));
    assert!(set.select_next_occurrence(&buf, "").is_none());
    assert!(set.select_next_occurrence(&buf, "zzz").is_none());
    assert_eq!(set.selections(), &[Selection::caret(pos(0, 0))]);
}

#[test]
fn test6_editor_actions_have_unique_editor_ids() {
    let all = EditorAction::all();
    assert_eq!(all.len(), 9);
    let mut ids: Vec<&str> = all.iter().map(|a| a.id()).collect();
    assert!(ids.iter().all(|id| id.starts_with("editor.")));
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 9);
    assert_eq!(EditorAction::Find.id(), "editor.find");
    assert_eq!(EditorAction::AddCursorBelow.id(), "editor.add_cursor_below");
}
