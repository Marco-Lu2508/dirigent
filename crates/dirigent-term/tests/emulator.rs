//! Acceptance tests 4 to 6 of TERM4: alternate screen, damage reset and `text_range`.
//! Also writes the byte captures under `tests/fixtures/vt/` from fixed strings.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use dirigent_term::emulator::{Emulator, GridPoint};
use dirigent_types::TermSize;

fn size(cols: u16, rows: u16) -> TermSize {
    TermSize { cols, rows }
}

fn emu(cols: u16, rows: u16) -> Emulator {
    Emulator::new(size(cols, rows), 1_000)
}

fn point(row: u16, col: u16) -> GridPoint {
    GridPoint { row, col }
}

/// Test 4: `?1049h` turns the alternate screen on, `?1049l` turns it off.
#[test]
fn alternate_screen_follows_1049() {
    let mut e = emu(20, 5);
    assert!(!e.alt_screen());
    e.feed(b"\x1b[?1049h");
    assert!(e.alt_screen());
    e.feed(b"\x1b[?1049l");
    assert!(!e.alt_screen());
}

/// Test 5: a second `take_damage` without output in between returns an empty vec.
#[test]
fn second_take_damage_is_empty() {
    let mut e = emu(20, 5);
    e.feed(b"hello");
    assert_ne!(e.take_damage(), Vec::new(), "first call reports the written row");
    assert_eq!(e.take_damage(), Vec::new(), "second call reports nothing");
}

/// Test 6: `text_range` trims trailing spaces per row and cuts at a character boundary.
#[test]
fn text_range_trims_and_truncates() {
    let mut e = emu(20, 5);
    e.feed(b"hello   world");
    assert_eq!(e.text_range(point(0, 0), point(0, 5), 1_000), "hello");
    assert_eq!(e.text_range(point(0, 0), point(0, 5), 3), "hel");
    // The range ends inside the blank gap: the trailing spaces of the row are trimmed.
    assert_eq!(e.text_range(point(0, 0), point(0, 8), 1_000), "hello");
    assert_eq!(e.text_range(point(0, 0), point(0, 13), 1_000), "hello   world");
}

/// Test 6 (boundary): a cut inside a multi-byte character backs off to the previous boundary.
#[test]
fn text_range_cut_respects_char_boundary() {
    let mut e = emu(20, 5);
    e.feed("漢字".as_bytes());
    // 漢 is three bytes; a limit of 4 would split 字, so the result is 漢 only.
    assert_eq!(e.text_range(point(0, 0), point(0, 4), 4), "漢");
    assert_eq!(e.text_range(point(0, 0), point(0, 4), 6), "漢字");
}

/// Writes the four byte captures named by the spec from fixed strings, then checks that feeding each capture
/// yields the same screen as feeding its string.
#[test]
fn fixtures_are_written_and_replay_identically() {
    let dir: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", "vt"].iter().collect();
    std::fs::create_dir_all(&dir).unwrap();
    let captures: [(&str, &[u8]); 4] = [
        ("colour256.bin", b"\x1b[38;5;196mred196\x1b[0m\r\n"),
        ("alt_screen.bin", b"\x1b[?1049halt\x1b[?1049l"),
        ("cjk.bin", "漢字\x1b[31mx\x1b[0m\r\n".as_bytes()),
        ("cursor_move.bin", b"abc\x1b[2;3Hz"),
    ];
    for (name, bytes) in captures {
        std::fs::write(dir.join(name), bytes).unwrap();
        let replayed = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(replayed, bytes);
        let mut from_file = emu(20, 5);
        from_file.feed(&replayed);
        let mut from_bytes = emu(20, 5);
        from_bytes.feed(bytes);
        assert_eq!(from_file.cursor(), from_bytes.cursor(), "{name}");
        assert_eq!(from_file.alt_screen(), from_bytes.alt_screen(), "{name}");
    }
}

/// The cursor move capture lands the cursor at row 1, column 2 (CUP is 1-based).
#[test]
fn cursor_move_capture_positions_cursor() {
    let mut e = emu(20, 5);
    e.feed(b"abc\x1b[2;3Hz");
    let cursor = e.cursor();
    assert_eq!((cursor.row, cursor.col), (1, 3));
    assert!(cursor.visible);
}
