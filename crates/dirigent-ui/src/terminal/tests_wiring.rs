//! Native tests of the pure parts behind the terminal pane's DOM listeners: keys, paste, IME, selection by pointer,
//! geometry, the input queue, the resize debounce, tab stepping and the palette commands. The listeners themselves
//! compile under wasm32 clippy only; no browser ran them.

use dirigent_types::{CellRun, Color, CursorState, RowDamage, TermFrame, TermSize, TerminalId};

use super::body::{base64_standard, close_path, input_body, input_path, resize_path};
use super::commands::{TermCommand, TermPlan, plan};
use super::geometry::{cell_from_pixel, fit_size};
use super::grid::Selection;
use super::input::{Composition, ImeEvent, ime_reduce};
use super::keys::paste_for_terminal;
use super::keys::{DomKey, Modes, committed_bytes, copy_text, dom_key_bytes, is_copy_chord, modes_of};
use super::mirror::Mirror;
use super::pointer::{SelectionChange, SelectionDrag};
use super::queue::{InputQueue, MAX_PENDING_BYTES, MAX_PENDING_CHUNKS, Push};
use super::resize::{QUIET_MS, ResizeDebounce};
use super::tabs::Tabs;

fn key(name: &str) -> DomKey<'_> {
    DomKey { name, ctrl: false, alt: false, shift: false, meta: false, composing: false, altgr: false }
}

fn id(raw: &str) -> TerminalId {
    TerminalId::new(raw)
}

/// Keys: a plain letter, Enter, arrows in both cursor modes and Ctrl-C reach the terminal as bytes.
#[test]
fn keys_become_bytes_with_the_cursor_mode_of_the_grid() {
    let normal = Modes::default();
    assert_eq!(dom_key_bytes(&key("a"), normal), Some(b"a".to_vec()));
    assert_eq!(dom_key_bytes(&key("Enter"), normal), Some(b"\r".to_vec()));
    assert_eq!(dom_key_bytes(&key("ArrowUp"), normal), Some(b"\x1b[A".to_vec()));
    let app = Modes { app_cursor: true, bracketed_paste: false };
    assert_eq!(dom_key_bytes(&key("ArrowUp"), app), Some(b"\x1bOA".to_vec()));
    let ctrl_c = DomKey { ctrl: true, ..key("c") };
    assert_eq!(dom_key_bytes(&ctrl_c, normal), Some(vec![3]));
}

/// The grid state decides the cursor mode: the alternate screen switches application cursor keys on.
#[test]
fn modes_follow_the_alternate_screen() {
    let mut mirror = Mirror::new(4, 2);
    assert_eq!(modes_of(&mirror), Modes { app_cursor: false, bracketed_paste: false });
    mirror.alt_screen = true;
    assert!(modes_of(&mirror).app_cursor);
}

/// Presses that stay with the browser or the app send nothing: composition, Meta chords, Ctrl+Shift chords, bare
/// modifier keys.
#[test]
fn reserved_presses_send_nothing() {
    let m = Modes::default();
    assert_eq!(dom_key_bytes(&DomKey { composing: true, ..key("a") }, m), None);
    assert_eq!(dom_key_bytes(&DomKey { meta: true, ..key("v") }, m), None);
    assert_eq!(dom_key_bytes(&DomKey { ctrl: true, shift: true, ..key("P") }, m), None);
    assert_eq!(dom_key_bytes(&key("Shift"), m), None);
    assert!(is_copy_chord("C", true, true));
    assert!(!is_copy_chord("c", true, false));
}

/// `AltGr` types a character: its Ctrl and Alt bits must not turn it into a control byte or an ESC prefix. An Option
/// composed character is typed text too.
#[test]
fn altgr_and_composed_characters_are_typed_text() {
    let m = Modes::default();
    let altgr = DomKey { ctrl: true, alt: true, altgr: true, ..key("@") };
    assert_eq!(dom_key_bytes(&altgr, m), Some(b"@".to_vec()));
    let option_a = DomKey { alt: true, ..key("å") };
    assert_eq!(dom_key_bytes(&option_a, m), Some("å".as_bytes().to_vec()));
    let alt_a = DomKey { alt: true, ..key("a") };
    assert_eq!(dom_key_bytes(&alt_a, m), Some(b"\x1ba".to_vec()));
}

/// Paste: line breaks become CR, ESC is removed, bracketed paste wraps, over 64 KiB is cut and flagged.
#[test]
fn paste_normalises_lines_wraps_and_cuts() {
    let plain = paste_for_terminal("a\r\nb\nc", false);
    assert_eq!(plain.bytes, b"a\rb\rc".to_vec());
    assert!(!plain.truncated);
    let bracketed = paste_for_terminal("x\u{1b}[201~y", true);
    assert!(bracketed.bytes.starts_with(b"\x1b[200~"));
    assert!(bracketed.bytes.ends_with(b"\x1b[201~"));
    let escapes = bracketed.bytes.iter().copied().filter(|b| *b == 0x1b).count();
    assert_eq!(escapes, 2);
    let big = paste_for_terminal(&"a".repeat(70_000), true);
    assert!(big.truncated);
    assert_eq!(big.bytes.len(), 64 * 1024);
}

/// IME: nothing is sent while composing; the committed text goes out once, on the end event.
#[test]
fn ime_commits_once_at_the_end() {
    let mut state = Composition::default();
    assert_eq!(ime_reduce(&mut state, ImeEvent::Start), None);
    assert_eq!(ime_reduce(&mut state, ImeEvent::Update("ka".into())), None);
    let sent = ime_reduce(&mut state, ImeEvent::End("か".into()));
    assert_eq!(sent.as_deref().map(committed_bytes), Some("か".as_bytes().to_vec()));
    assert_eq!(ime_reduce(&mut state, ImeEvent::End(String::new())), None);
}

fn mirror_with(text: &str) -> Mirror {
    let cols = u16::try_from(text.chars().count()).unwrap_or(1).max(1);
    let mut mirror = Mirror::new(cols, 1);
    let run = CellRun { col: 0, text: text.to_owned(), fg: Color::Default, bg: Color::Default, flags: 0 };
    let frame = TermFrame {
        seq: 1,
        rows: vec![RowDamage { row: 0, runs: vec![run] }],
        cursor: CursorState { row: 0, col: 0, visible: true },
        alt_screen: false,
    };
    let _ = mirror.apply_frame(frame);
    mirror
}

/// Copy: the selected cells are the clipboard text; no selection and a blank selection copy nothing.
#[test]
fn copy_takes_the_selected_cells_only() {
    let mirror = mirror_with("hello world");
    let sel = Selection { start: (0, 6), end: (0, 10) };
    assert_eq!(copy_text(&mirror, Some(&sel)).as_deref(), Some("world"));
    assert_eq!(copy_text(&mirror, None), None);
    let blank = mirror_with("a          ");
    let after = Selection { start: (0, 3), end: (0, 8) };
    assert_eq!(copy_text(&blank, Some(&after)), None);
}

/// Pixel to cell: cells of 10 x 20 px on a 5 x 3 grid; points outside are clamped; an unmeasured grid has no cell.
#[test]
fn cell_from_pixel_maps_and_clamps() {
    let at = |x, y| cell_from_pixel(x, y, 50.0, 60.0, 5, 3);
    assert_eq!(at(0.0, 0.0), Some((0, 0)));
    assert_eq!(at(19.9, 20.0), Some((1, 1)));
    assert_eq!(at(49.9, 59.9), Some((2, 4)));
    assert_eq!(at(500.0, 500.0), Some((2, 4)));
    assert_eq!(at(-30.0, -1.0), Some((0, 0)));
    assert_eq!(cell_from_pixel(1.0, 1.0, 0.0, 60.0, 5, 3), None);
    assert_eq!(cell_from_pixel(1.0, 1.0, 50.0, 60.0, 0, 3), None);
    assert_eq!(cell_from_pixel(f64::NAN, 1.0, 50.0, 60.0, 5, 3), Some((0, 0)));
}

/// Fit: whole cells that fit, clamped to 1..=500; a hidden viewport gives no size.
#[test]
fn fit_size_counts_whole_cells_and_clamps() {
    assert_eq!(fit_size(805.0, 410.0, 8.0, 20.0), Some(TermSize { cols: 100, rows: 20 }));
    assert_eq!(fit_size(3.0, 3.0, 8.0, 20.0), Some(TermSize { cols: 1, rows: 1 }));
    assert_eq!(fit_size(100_000.0, 100_000.0, 8.0, 20.0), Some(TermSize { cols: 500, rows: 500 }));
    assert_eq!(fit_size(0.0, 100.0, 8.0, 20.0), None);
    assert_eq!(fit_size(100.0, 100.0, 0.0, 20.0), None);
}

/// Selection by pointer: a click selects nothing, a drag selects from the anchor, the end of the drag keeps it.
#[test]
fn drag_selects_from_the_anchor_and_a_click_selects_nothing() {
    let mut drag = SelectionDrag::default();
    let mut shown = Some(Selection { start: (0, 0), end: (0, 1) });
    drag.down((1, 2)).apply(&mut shown);
    assert_eq!(shown, None, "a press clears the old selection");
    assert_eq!(drag.drag((1, 2)), SelectionChange::Keep);
    let change = drag.drag((2, 4));
    assert_eq!(change, SelectionChange::Set(Selection { start: (1, 2), end: (2, 4) }));
    change.apply(&mut shown);
    drag.up();
    assert!(!drag.active());
    assert_eq!(drag.drag((3, 3)), SelectionChange::Keep, "no drag after the button went up");
    assert_eq!(shown, Some(Selection { start: (1, 2), end: (2, 4) }));
}

/// Queue: chunks leave in order, one request at a time, joined up to the request limit.
#[test]
fn input_queue_keeps_order_and_one_request_in_flight() {
    let mut queue = InputQueue::default();
    assert_eq!(queue.push(b"ab".to_vec()), Push::Queued);
    assert_eq!(queue.push(b"cd".to_vec()), Push::Queued);
    assert_eq!(queue.next(), Some(b"abcd".to_vec()));
    assert_eq!(queue.push(b"ef".to_vec()), Push::Queued);
    assert_eq!(queue.next(), None, "a request is still in flight");
    queue.complete();
    assert_eq!(queue.next(), Some(b"ef".to_vec()));
    queue.complete();
    assert_eq!(queue.next(), None);
    let mut big = InputQueue::default();
    big.push(vec![b'a'; 40_000]);
    big.push(vec![b'b'; 40_000]);
    assert_eq!(big.next().map(|b| b.len()), Some(40_000), "one request never exceeds 64 KiB");
    big.complete();
    assert_eq!(big.next().map(|b| b.len()), Some(40_000));
}

/// Queue bounds: input over either bound is dropped with a count, older input is kept, the count is taken once.
#[test]
fn input_queue_drops_new_input_over_its_bounds() {
    let mut queue = InputQueue::default();
    assert_eq!(queue.next(), None);
    queue.push(b"first".to_vec());
    let _ = queue.next();
    for _ in 0..MAX_PENDING_CHUNKS {
        assert_eq!(queue.push(b"k".to_vec()), Push::Queued);
    }
    assert_eq!(queue.push(b"k".to_vec()), Push::Dropped);
    assert_eq!(queue.take_dropped(), 1);
    assert_eq!(queue.take_dropped(), 0);
    let mut bytes = InputQueue::default();
    assert_eq!(bytes.push(vec![0; MAX_PENDING_BYTES]), Push::Queued);
    assert_eq!(bytes.push(vec![0; 1]), Push::Dropped);
    assert_eq!(bytes.push(Vec::new()), Push::Queued, "an empty chunk is no input");
}

/// A failed request discards what waits (later bytes must not overtake the lost ones) and counts it.
#[test]
fn a_failed_request_discards_waiting_input() {
    let mut queue = InputQueue::default();
    queue.push(b"a".to_vec());
    let _ = queue.next();
    queue.push(b"b".to_vec());
    queue.push(b"c".to_vec());
    queue.fail();
    assert_eq!(queue.take_dropped(), 2);
    assert_eq!(queue.next(), None);
    assert!(!queue.in_flight());
}

/// Resize debounce: a size is sent only after the quiet period, only the last one of a burst, and not when the
/// terminal already has it.
#[test]
fn resize_waits_for_quiet_and_sends_the_last_size() {
    let size = |cols| TermSize { cols, rows: 24 };
    let current = size(80);
    let mut debounce = ResizeDebounce::default();
    debounce.observe(size(90), 1_000);
    assert_eq!(debounce.poll(1_000 + QUIET_MS - 1, current), None);
    debounce.observe(size(100), 1_100);
    assert_eq!(debounce.poll(1_000 + QUIET_MS, current), None, "the newer size restarted the wait");
    assert_eq!(debounce.poll(1_100 + QUIET_MS, current), Some(size(100)));
    assert_eq!(debounce.poll(9_999, current), None, "a size is consumed once");
    debounce.observe(current, 2_000);
    assert_eq!(debounce.poll(2_000 + QUIET_MS, current), None, "the terminal already has this size");
    debounce.observe(size(90), 3_000);
    debounce.observe(size(90), 3_100);
    assert_eq!(
        debounce.poll(3_000 + QUIET_MS, current),
        Some(size(90)),
        "a repeated value keeps its timestamp"
    );
}

/// Request builders: paths carry the terminal id; the body is standard base64 (RFC 4648 vectors).
#[test]
fn request_paths_and_bodies() {
    let t = id("t-7");
    assert_eq!(input_path(&t), "/api/v1/terminals/t-7/input");
    assert_eq!(resize_path(&t), "/api/v1/terminals/t-7/resize");
    assert_eq!(close_path(&t), "/api/v1/terminals/t-7");
    let vectors = [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("foobar", "Zm9vYmFy"),
    ];
    for (raw, want) in vectors {
        assert_eq!(base64_standard(raw.as_bytes()), want);
    }
    assert_eq!(input_body(&[0x1b, b'[', b'A', 0xff]).data_b64, "G1tB/w==");
}

fn tabs_of(ids: &[&str], active: &str) -> Tabs {
    let mut tabs = Tabs::default();
    for name in ids {
        tabs.add(id(name), (*name).to_owned());
    }
    assert!(tabs.activate(&id(active)));
    tabs
}

/// Tab stepping wraps in both directions and does nothing without tabs.
#[test]
fn next_and_prev_wrap_around() {
    let mut tabs = tabs_of(&["a", "b", "c"], "c");
    assert!(tabs.next());
    assert_eq!(tabs.active, Some(id("a")));
    assert!(tabs.prev());
    assert_eq!(tabs.active, Some(id("c")));
    assert!(tabs.prev());
    assert_eq!(tabs.active, Some(id("b")));
    let mut empty = Tabs::default();
    assert!(!empty.next() && !empty.prev());
    assert_eq!(empty.active, None);
}

/// The four palette commands against the tab state.
#[test]
fn palette_commands_act_on_the_tab_state() {
    let mut tabs = tabs_of(&["a", "b"], "a");
    assert_eq!(plan(TermCommand::Next, &mut tabs, true), TermPlan::Activated);
    assert_eq!(tabs.active, Some(id("b")));
    assert_eq!(plan(TermCommand::Prev, &mut tabs, true), TermPlan::Activated);
    assert_eq!(tabs.active, Some(id("a")));
    assert_eq!(plan(TermCommand::Close, &mut tabs, true), TermPlan::Close(id("a")));
    assert_eq!(plan(TermCommand::New, &mut tabs, true), TermPlan::Create);
    assert_eq!(plan(TermCommand::New, &mut tabs, false), TermPlan::NoSession);
    let mut none = Tabs::default();
    assert_eq!(plan(TermCommand::Close, &mut none, true), TermPlan::NoTerminal);
    assert_eq!(plan(TermCommand::Next, &mut none, true), TermPlan::NoTerminal);
}
