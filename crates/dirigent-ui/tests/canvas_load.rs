//! UIW1 native tests: the board choice, the note text rule, the placement grid and the URL segment encoding of the canvas
//! pane. The module is included by path, as the other browser tests include theirs.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/canvas/pick.rs"]
mod pick;

use dirigent_types::BoardId;
use pick::{MAX_NOTE_BYTES, encode_segment, next_position, note_text, pick_board};

fn board(name: &str) -> BoardId {
    BoardId::new(name)
}

#[test]
fn empty_list_picks_no_board() {
    assert_eq!(pick_board(&[], None), None);
    assert_eq!(pick_board(&[], Some(&board("a"))), None);
}

#[test]
fn first_board_is_picked_when_nothing_is_shown() {
    let boards = [board("first"), board("second")];
    assert_eq!(pick_board(&boards, None), Some(board("first")));
}

#[test]
fn shown_board_is_kept_while_the_list_still_holds_it() {
    let boards = [board("first"), board("second")];
    assert_eq!(pick_board(&boards, Some(&board("second"))), Some(board("second")));
}

#[test]
fn vanished_board_falls_back_to_the_first() {
    let boards = [board("first")];
    assert_eq!(pick_board(&boards, Some(&board("gone"))), Some(board("first")));
}

#[test]
fn note_text_is_trimmed_and_refused_when_empty_or_too_long() {
    assert_eq!(note_text("  hi  "), Some("hi".to_owned()));
    assert_eq!(note_text("   "), None);
    assert_eq!(note_text(""), None);
    let exact = "a".repeat(MAX_NOTE_BYTES);
    assert_eq!(note_text(&exact), Some(exact.clone()));
    assert_eq!(note_text(&format!("{exact}b")), None);
}

#[test]
fn placement_fills_rows_of_eight_thirty_two_apart() {
    assert_eq!(next_position(0), (0.0, 0.0));
    assert_eq!(next_position(1), (32.0, 0.0));
    assert_eq!(next_position(7), (224.0, 0.0));
    assert_eq!(next_position(8), (0.0, 32.0));
    assert_eq!(next_position(17), (32.0, 64.0));
}

#[test]
fn segments_keep_unreserved_characters_and_escape_the_rest() {
    assert_eq!(encode_segment("board-1_a.b~c"), "board-1_a.b~c");
    assert_eq!(encode_segment("a/b c?#"), "a%2Fb%20c%3F%23");
    assert_eq!(encode_segment("../x"), "..%2Fx");
}
