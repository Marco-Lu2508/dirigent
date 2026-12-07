//! Acceptance tests 1 to 3 and 7 of TERM4: colour runs in frames, wide characters, and attribute-split runs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dirigent_term::emulator::Emulator;
use dirigent_term::frame::{build_frame, build_snapshot};
use dirigent_types::{CellRun, Color, RowDamage, TermSize};

fn emu(cols: u16, rows: u16) -> Emulator {
    Emulator::new(TermSize { cols, rows }, 1_000)
}

fn run(col: u16, text: &str, fg: Color) -> CellRun {
    CellRun { col, text: text.to_owned(), fg, bg: Color::Default, flags: 0 }
}

/// Test 1: a red word yields one row with one run `red` in colour 1.
#[test]
fn red_word_is_one_indexed_run() {
    let mut e = emu(20, 5);
    e.feed(b"\x1b[31mred\x1b[0m");
    let frame = build_frame(1, &mut e);
    assert_eq!(frame.rows.len(), 1);
    assert_eq!(frame.rows[0].row, 0);
    assert_eq!(frame.rows[0].runs.len(), 1);
    assert_eq!(frame.rows[0].runs[0].text, "red");
    assert_eq!(frame.rows[0].runs[0].fg, Color::Indexed(1));
}

/// Test 2: `38;5;196` gives `Indexed(196)`, `38;2;1;2;3` gives `Rgb(1, 2, 3)`.
#[test]
fn extended_colours_map_exactly() {
    let mut e = emu(20, 5);
    e.feed(b"\x1b[38;5;196ma\x1b[38;2;1;2;3mb");
    let frame = build_frame(1, &mut e);
    let runs = &frame.rows[0].runs;
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].fg, Color::Indexed(196));
    assert_eq!(runs[1].fg, Color::Rgb(1, 2, 3));
}

/// Test 3: `漢字` is two wide cells in one run; the spacers are not emitted, and the next run starts at column 4.
#[test]
fn cjk_line_runs_skip_spacers() {
    let mut e = emu(20, 5);
    e.feed("漢字\x1b[31mx".as_bytes());
    let frame = build_frame(1, &mut e);
    let runs = &frame.rows[0].runs;
    assert_eq!(runs.len(), 2);
    // Flags are the emulator's bits; bit 5 (0x20) is WIDE_CHAR, which marks the run as wide text.
    let wide =
        CellRun { col: 0, text: "漢字".to_owned(), fg: Color::Default, bg: Color::Default, flags: 0x20 };
    assert_eq!(runs[0], wide);
    assert_eq!(runs[1].col, 4);
    assert_eq!(runs[1].text, "x");
}

/// Test 7 (strengthened): a mid-row attribute change must split the row into two runs. Under the broken merge that
/// ignores attributes, the plain word after a red word would be folded into one run, so this test catches it.
#[test]
fn attribute_change_splits_runs() {
    let mut e = emu(20, 5);
    e.feed(b"\x1b[31mred\x1b[0m plain");
    let frame = build_frame(1, &mut e);
    let runs = &frame.rows[0].runs;
    assert_eq!(runs.len(), 2, "red and plain must not merge: {runs:?}");
    assert_eq!(runs[0], run(0, "red", Color::Indexed(1)));
    assert_eq!(runs[1], run(3, " plain", Color::Default));
}

/// Test 7 (mutation TERM4): an attribute change WITHOUT a colour change must split the run too. Bold alone keeps the
/// colours equal, so a merge that compares only `fg` and `bg` (ignoring the flags) folds `bold` into `plain `.
#[test]
fn flags_only_change_splits_runs() {
    let mut e = emu(20, 5);
    e.feed(b"plain \x1b[1mbold\x1b[0m");
    let frame = build_frame(1, &mut e);
    let runs = &frame.rows[0].runs;
    assert_eq!(runs.len(), 2, "bold alone must start a new run: {runs:?}");
    assert_eq!(runs[0].text, "plain ");
    assert_eq!(runs[0].flags, 0);
    assert_eq!(runs[1].text, "bold");
    assert_ne!(runs[1].flags, 0, "the bold run must carry its flag");
    assert_eq!((runs[0].fg, runs[1].fg), (Color::Default, Color::Default));
}

/// A snapshot reads the full visible grid, the cursor and the scrollback length, and keeps the damage intact.
#[test]
fn snapshot_reads_full_grid_without_resetting_damage() {
    let mut e = emu(10, 3);
    e.feed(b"top\r\nmid");
    let snap = build_snapshot(7, &e);
    assert_eq!(snap.seq, 7);
    assert_eq!((snap.cols, snap.rows), (10, 3));
    assert_eq!(snap.rows_content.len(), 3);
    assert_eq!(snap.rows_content[0].runs[0].text, "top");
    assert_eq!(snap.rows_content[1].runs[0].text, "mid");
    assert_eq!(snap.rows_content[2].runs, Vec::<CellRun>::new());
    assert_eq!(snap.history_lines, 0);
    // The damage of the feed is still pending after a snapshot.
    assert_ne!(build_frame(8, &mut e).rows, Vec::<RowDamage>::new());
}
