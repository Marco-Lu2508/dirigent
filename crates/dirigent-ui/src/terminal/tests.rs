//! Native tests of the pure terminal parts: the mirror (frame order, gaps, snapshots, wide characters), the palette
//! mapping, the run list and the repaint budget of the client apply path.

use std::time::Instant;

use dirigent_types::{CellRun, Color, CursorState, RowDamage, TermFrame, TermSnapshot};

use super::grid::{self, Selection};
use super::mirror::{ApplyOutcome, Mirror};

const CURSOR: CursorState = CursorState { row: 0, col: 0, visible: true };

fn run(col: u16, text: &str) -> CellRun {
    CellRun { col, text: text.to_owned(), fg: Color::Default, bg: Color::Default, flags: 0 }
}

fn frame(seq: u64, rows: Vec<RowDamage>) -> TermFrame {
    TermFrame { seq, rows, cursor: CURSOR, alt_screen: false }
}

fn row(row: u16, runs: Vec<CellRun>) -> RowDamage {
    RowDamage { row, runs }
}

/// Test 1: frames 1, 2, 3 apply in order and the grid shows the text of frame 3.
#[test]
fn frames_one_two_three_apply_in_order() {
    let mut mirror = Mirror::new(10, 2);
    assert_eq!(mirror.apply_frame(frame(1, vec![row(0, vec![run(0, "one")])])), ApplyOutcome::Applied);
    assert_eq!(mirror.apply_frame(frame(2, vec![row(0, vec![run(0, "two")])])), ApplyOutcome::Applied);
    assert_eq!(mirror.apply_frame(frame(3, vec![row(0, vec![run(0, "three")])])), ApplyOutcome::Applied);
    assert_eq!(mirror.seq, 3);
    assert_eq!(mirror.row_text(0).trim_end(), "three");
}

/// Test 2: frame 5 after frame 2 is a gap that expects 3, and the grid stays as it was.
#[test]
fn frame_five_after_two_is_a_gap_and_changes_nothing() {
    let mut mirror = Mirror::new(10, 2);
    mirror.apply_frame(frame(1, vec![row(0, vec![run(0, "a")])]));
    mirror.apply_frame(frame(2, vec![row(0, vec![run(0, "b")])]));
    let before = mirror.clone();
    let outcome = mirror.apply_frame(frame(5, vec![row(0, vec![run(0, "x")])]));
    assert_eq!(outcome, ApplyOutcome::Gap { expected: 3 });
    assert_eq!(mirror, before);
}

/// Test 3: a snapshot at seq 40 followed by frame 41 applies.
#[test]
fn snapshot_at_forty_then_frame_forty_one_applies() {
    let mut mirror = Mirror::new(4, 1);
    mirror.apply_snapshot(TermSnapshot {
        seq: 40,
        cols: 4,
        rows: 1,
        rows_content: vec![row(0, vec![run(0, "snap")])],
        cursor: CURSOR,
        alt_screen: false,
        history_lines: 7,
    });
    assert_eq!(mirror.seq, 40);
    assert_eq!(mirror.row_text(0), "snap");
    assert_eq!(mirror.history_lines, 7);
    assert_eq!(mirror.apply_frame(frame(41, vec![row(0, vec![run(0, "next")])])), ApplyOutcome::Applied);
}

/// Test 4: a wide character at column 0 occupies columns 0 and 1; the next run starts at column 2.
#[test]
fn wide_character_takes_two_columns_and_next_run_starts_at_two() {
    let mut mirror = Mirror::new(6, 1);
    let styled =
        CellRun { col: 2, text: "a".to_owned(), fg: Color::Indexed(1), bg: Color::Default, flags: 0 };
    mirror.apply_frame(frame(1, vec![row(0, vec![run(0, "漢"), styled])]));
    assert_eq!(mirror.cells[0][0].width, 2);
    assert_eq!(mirror.cells[0][1].width, 0);
    let runs = grid::row_runs(&mirror.cells[0]);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].col, 0);
    assert_eq!(runs[0].text, "漢");
    assert_eq!(runs[1].col, 2);
    assert_eq!(runs[1].text, "a");
}

/// Test 5: `Indexed(196)` maps to the palette value #ff0000 (cube index 196 = 5,0,0 on the 6x6x6 cube).
#[test]
fn indexed_196_maps_to_palette_red() {
    assert_eq!(grid::css_color(Color::Indexed(196)).as_deref(), Some("#ff0000"));
    assert_eq!(grid::css_color(Color::Rgb(1, 2, 3)).as_deref(), Some("#010203"));
    assert_eq!(grid::css_color(Color::Default), None);
    assert_eq!(grid::palette_rgb(232), (8, 8, 8));
}

#[test]
fn selection_covers_reading_order_and_row_ranges() {
    let sel = Selection { start: (0, 2), end: (1, 3) };
    assert!(sel.contains(0, 2));
    assert!(!sel.contains(0, 1));
    assert!(sel.contains(1, 3));
    assert!(!sel.contains(1, 4));
    assert_eq!(sel.row_range(0, 5), Some(2..5));
    assert_eq!(sel.row_range(1, 5), Some(0..4));
    assert_eq!(sel.row_range(2, 5), None);
}

/// Budget (design section 8): applying a full 200x50 snapshot with 256 colours and building its run list takes
/// under 16 ms. Measured on the client apply path only, not the DOM paint.
#[test]
fn full_200x50_repaint_with_256_colours_is_under_16_ms() {
    let rows: Vec<RowDamage> = (0..50u16)
        .map(|r| {
            let runs = (0..200u16)
                .map(|c| CellRun {
                    col: c,
                    text: "x".to_owned(),
                    fg: Color::Indexed(u8::try_from((c + r) % 256).unwrap_or(0)),
                    bg: Color::Default,
                    flags: 0,
                })
                .collect();
            row(r, runs)
        })
        .collect();
    let snap = TermSnapshot {
        seq: 1,
        cols: 200,
        rows: 50,
        rows_content: rows,
        cursor: CURSOR,
        alt_screen: false,
        history_lines: 0,
    };
    let mut mirror = Mirror::new(200, 50);
    let started = Instant::now();
    mirror.apply_snapshot(snap);
    let runs = grid::grid_runs(&mirror);
    let elapsed = started.elapsed();
    assert_eq!(runs.len(), 50);
    assert!(elapsed.as_millis() < 16, "repaint took {elapsed:?}");
}

/// Stream reducer: opening sends `since` = last applied seq; a gap asks for a snapshot and the snapshot resumes it.
#[test]
fn stream_connects_with_since_and_resyncs_on_gap() {
    use super::stream::{Phase, StreamAction, StreamEvent, StreamState};
    let mut stream = StreamState::default();
    assert_eq!(stream.apply(StreamEvent::Start), StreamAction::Connect { since: 0 });
    assert_eq!(stream.apply(StreamEvent::Opened), StreamAction::None);
    assert_eq!(stream.apply(StreamEvent::Frame { seq: 3 }), StreamAction::None);
    assert_eq!(stream.apply(StreamEvent::Gap), StreamAction::FetchSnapshot);
    assert_eq!(stream.phase, Phase::Resyncing);
    assert_eq!(stream.apply(StreamEvent::Snapshot { seq: 40 }), StreamAction::None);
    assert_eq!(stream.phase, Phase::Open);
    assert_eq!(stream.last_seq, 40);
}

/// Stream reducer: a closed socket schedules a retry with backoff; the timer reconnects with the last seq.
#[test]
fn stream_retries_with_backoff_then_resumes_after_last_seq() {
    use std::time::Duration;

    use super::stream::{Phase, StreamAction, StreamEvent, StreamState};
    let mut stream = StreamState::default();
    stream.apply(StreamEvent::Start);
    stream.apply(StreamEvent::Opened);
    stream.apply(StreamEvent::Frame { seq: 7 });
    assert_eq!(stream.apply(StreamEvent::Closed), StreamAction::Retry(Duration::from_millis(500)));
    assert_eq!(stream.phase, Phase::Retrying);
    assert_eq!(stream.apply(StreamEvent::RetryTimer), StreamAction::Connect { since: 7 });
    assert_eq!(stream.apply(StreamEvent::Closed), StreamAction::Retry(Duration::from_millis(1000)));
}

/// Stream reducer: a successful open resets the backoff to its first delay.
#[test]
fn successful_open_resets_backoff() {
    use std::time::Duration;

    use super::stream::{StreamAction, StreamEvent, StreamState};
    let mut stream = StreamState::default();
    stream.apply(StreamEvent::Start);
    stream.apply(StreamEvent::Closed);
    stream.apply(StreamEvent::RetryTimer);
    stream.apply(StreamEvent::Closed);
    stream.apply(StreamEvent::RetryTimer);
    stream.apply(StreamEvent::Opened);
    assert_eq!(stream.apply(StreamEvent::Closed), StreamAction::Retry(Duration::from_millis(500)));
}

/// Terminal state fold: a frame with a gap marks the terminal for a snapshot, and the snapshot clears the mark.
#[test]
fn terminal_event_fold_requests_snapshot_on_gap_and_clears_it() {
    use dirigent_types::{TerminalEvent, TerminalId};

    use super::state::TerminalsState;
    let id = TerminalId::new("t1");
    let mut state = TerminalsState::default();
    state.apply_event(&TerminalEvent::Created(sample_info(&id)));
    state.apply_event(&TerminalEvent::Frame(id.clone(), frame(1, vec![row(0, vec![run(0, "a")])])));
    state.apply_event(&TerminalEvent::Frame(id.clone(), frame(4, vec![row(0, vec![run(0, "z")])])));
    assert_eq!(state.take_snapshot_requests(), vec![id.clone()]);
    assert!(state.apply_snapshot(
        &id,
        TermSnapshot {
            seq: 4,
            cols: 10,
            rows: 2,
            rows_content: vec![row(0, vec![run(0, "snap")])],
            cursor: CURSOR,
            alt_screen: false,
            history_lines: 0,
        },
    ));
    assert_eq!(state.take_snapshot_requests().len(), 0);
    assert_eq!(state.entries[&id].mirror.row_text(0).trim_end(), "snap");
}

/// Terminal state fold: a `Closed` event removes the terminal and its tab.
#[test]
fn closed_event_removes_entry_and_tab() {
    use dirigent_types::{TerminalEvent, TerminalId};

    use super::state::TerminalsState;
    let id = TerminalId::new("t2");
    let mut state = TerminalsState::default();
    state.apply_event(&TerminalEvent::Created(sample_info(&id)));
    state.tabs.add(id.clone(), "shell".to_owned());
    state.apply_event(&TerminalEvent::Closed(id.clone()));
    assert!(state.entries.is_empty());
    assert_eq!(state.tabs.items.len(), 0);
    assert_eq!(state.tabs.active, None);
}

fn sample_info(id: &dirigent_types::TerminalId) -> dirigent_types::TerminalInfo {
    use dirigent_types::{SessionId, TerminalInfo, TerminalState};
    TerminalInfo {
        id: id.clone(),
        session: SessionId::new("s1"),
        project: None,
        title: "shell".to_owned(),
        cwd_rel: String::new(),
        cols: 10,
        rows: 2,
        state: TerminalState::Running,
        exit_code: None,
        sandbox: false,
        created_at_ms: 0,
    }
}
