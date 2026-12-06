//! PB12 store tests: canvas boards and items (migration 0010). Real SQLite files in temporary directories;
//! synthetic data only.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use dirigent_store::canvas::MAX_ITEMS_PER_BOARD;
use dirigent_store::{CanvasError, Store};
use dirigent_types::{BoardId, CanvasItem, CanvasKind};

fn item(id: u64, z: i32) -> CanvasItem {
    CanvasItem {
        id,
        kind: CanvasKind::Note,
        x: 1.0,
        y: 2.0,
        w: 30.0,
        h: 40.0,
        z,
        ref_id: format!("note-{id}"),
    }
}

/// Test 1: 200 items fit, and `items` returns all of them.
#[test]
fn two_hundred_items_fit() {
    let store = Store::open_in_memory().expect("open");
    let board = store.canvas().create_board("main").expect("board");
    for id in 0..200 {
        store.canvas().add_item(&board, item(id, 0)).expect("add");
    }
    assert_eq!(store.canvas().items(&board).expect("items").len(), 200);
}

/// Test 2: the 201st item is refused and the count stays at 200.
#[test]
fn item_201_is_refused() {
    let store = Store::open_in_memory().expect("open");
    let board = store.canvas().create_board("main").expect("board");
    for id in 0..200 {
        store.canvas().add_item(&board, item(id, 0)).expect("add");
    }
    assert_eq!(MAX_ITEMS_PER_BOARD, 200);
    match store.canvas().add_item(&board, item(200, 0)) {
        Err(CanvasError::BoardFull) => {}
        other => panic!("expected BoardFull, got {other:?}"),
    }
    assert_eq!(store.canvas().items(&board).expect("items").len(), 200);
}

/// Test 3: a NaN coordinate is refused and the stored position is unchanged.
#[test]
fn nan_move_is_refused_and_keeps_position() {
    let store = Store::open_in_memory().expect("open");
    let board = store.canvas().create_board("main").expect("board");
    store.canvas().add_item(&board, item(7, 0)).expect("add");
    match store.canvas().move_item(&board, 7, f64::NAN, 0.0) {
        Err(CanvasError::BadCoordinate) => {}
        other => panic!("expected BadCoordinate, got {other:?}"),
    }
    let stored = store.canvas().items(&board).expect("items");
    assert_eq!((stored[0].x, stored[0].y), (1.0, 2.0));
}

/// Test 4: items come back in z order, then id order.
#[test]
fn items_are_ordered_by_z() {
    let store = Store::open_in_memory().expect("open");
    let board = store.canvas().create_board("main").expect("board");
    store.canvas().add_item(&board, item(1, 3)).expect("add 3");
    store.canvas().add_item(&board, item(2, 1)).expect("add 1");
    store.canvas().add_item(&board, item(3, 2)).expect("add 2");
    let zs: Vec<i32> = store.canvas().items(&board).expect("items").iter().map(|i| i.z).collect();
    assert_eq!(zs, vec![1, 2, 3]);
}

/// Test 5: removing an unknown id succeeds and changes nothing.
#[test]
fn remove_unknown_is_idempotent() {
    let store = Store::open_in_memory().expect("open");
    let board = store.canvas().create_board("main").expect("board");
    store.canvas().add_item(&board, item(1, 0)).expect("add");
    store.canvas().remove_item(&board, 999).expect("remove unknown");
    assert_eq!(store.canvas().items(&board).expect("items").len(), 1);
}

/// Test 6: items and positions survive closing and reopening the database file.
#[test]
fn items_survive_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("canvas.db");
    let board: BoardId;
    let before: Vec<CanvasItem>;
    {
        let store = Store::open(&path).expect("open");
        board = store.canvas().create_board("main").expect("board");
        store.canvas().add_item(&board, item(1, 0)).expect("add 1");
        store.canvas().add_item(&board, item(2, 1)).expect("add 2");
        store.canvas().move_item(&board, 2, 10.5, -4.25).expect("move");
        before = store.canvas().items(&board).expect("items");
    }
    let store = Store::open(&path).expect("reopen");
    assert_eq!(store.canvas().items(&board).expect("items after reopen"), before);
    assert_eq!(store.canvas().list_boards().expect("boards"), vec![board]);
}

/// An over-long or empty `ref_id` is refused and nothing is stored.
#[test]
fn bad_ref_id_is_refused() {
    let store = Store::open_in_memory().expect("open");
    let board = store.canvas().create_board("main").expect("board");
    let mut long = item(1, 0);
    long.ref_id = "x".repeat(129);
    assert!(matches!(store.canvas().add_item(&board, long), Err(CanvasError::BadRefId)));
    let mut empty = item(2, 0);
    empty.ref_id = String::new();
    assert!(matches!(store.canvas().add_item(&board, empty), Err(CanvasError::BadRefId)));
    assert_eq!(store.canvas().items(&board).expect("items").len(), 0);
}
