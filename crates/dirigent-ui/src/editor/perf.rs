//! Keystroke path of the editor: the pure row-refresh computation (native-tested) and the browser timing hook that
//! `dirigent-bench` uses for scenario ED-B1 (P2-editor-2 section 7). Compiled only for tests or with the `perf` feature.
//!
//! The production path (`view.rs`) needs no call into this module: each row reads its own text through a `Memo`, so a
//! row re-renders only when its text changes. `rows_to_refresh` states which rows an edit touches; the tests below
//! check that computation and time it natively on a 50,000-line buffer.

use std::ops::Range;

use dirigent_editor::buffer::Changed;

/// Row keys (line numbers) whose content must be refreshed after one successful edit, restricted to `visible`.
///
/// When the line count did not change, only the changed lines inside `visible` are returned. When it changed (Enter,
/// a break inserted or removed), keys are line numbers, so every visible row from the first changed line down shows
/// different text and is returned.
#[must_use]
pub fn rows_to_refresh(
    changed: &Changed,
    lines_before: u32,
    lines_after: u32,
    visible: Range<u32>,
) -> Vec<u32> {
    let end = if lines_before == lines_after { changed.lines.end } else { visible.end };
    let start = changed.lines.start.max(visible.start);
    let end = end.min(visible.end);
    (start..end).collect()
}

/// Browser timing of the keystroke path for ED-B1: milliseconds per keystroke, `performance.now()` around the textarea
/// `input` dispatch on `host` (the element that holds the editor's `.ed-input` textarea), `n` times.
///
/// Deviation from P2-editor-tasks-4 ED22: the spec also waits one `request_animation_frame` per keystroke. This
/// function is synchronous and does not wait for a frame, so it times the handler dispatch only. The full path,
/// including the frame, is measured in the ED29 browser harness and is not verified here (no browser on this host).
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn measure_keystroke(host: &web_sys::HtmlElement, n: usize) -> Vec<f64> {
    use wasm_bindgen::JsCast;

    let Some(perf) = web_sys::window().and_then(|w| w.performance()) else { return Vec::new() };
    let Some(textarea) = host
        .query_selector(".ed-input")
        .ok()
        .flatten()
        .and_then(|el| el.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
    else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        textarea.set_value("x");
        let Ok(event) = web_sys::Event::new("input") else { break };
        let start = perf.now();
        if textarea.dispatch_event(&event).is_err() {
            break;
        }
        out.push(perf.now() - start);
    }
    out
}

#[cfg(test)]
#[allow(clippy::print_stderr)] // The p95 line is the measurement the commit body records.
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::editor::viewport::{LINE_HEIGHT_PX, OVERSCAN_ROWS, VIEWPORT_PX, visible_range};
    use dirigent_editor::buffer::Buffer;
    use dirigent_editor::edit::EditCommand;
    use dirigent_editor::lines::Position;

    /// A buffer of `n` numbered lines, each terminated by a line break.
    fn numbered(n: u32) -> Buffer {
        let mut text = String::new();
        for i in 0..n {
            // Writing into a String cannot fail.
            let _ = std::fmt::Write::write_fmt(&mut text, format_args!("line {i}\n"));
        }
        Buffer::from_text(&text)
    }

    /// Visible range of a 50,000-line buffer scrolled to line 25,000.
    fn visible_at_25000(total: u32) -> Range<u32> {
        visible_range(total, 25_000.0 * LINE_HEIGHT_PX, VIEWPORT_PX, LINE_HEIGHT_PX, OVERSCAN_ROWS)
    }

    fn insert_at(line: u32, text: &str) -> EditCommand {
        EditCommand::Insert { at: Position { line, col: 0 }, text: text.to_owned() }
    }

    #[test]
    fn typing_in_a_50000_line_buffer_refreshes_at_most_one_row() {
        // ED22 acceptance test 2 (pure form): a keystroke without a line break changes one line.
        let mut buffer = numbered(50_000);
        let visible = visible_at_25000(buffer.len_lines());
        for _ in 0..200 {
            let before = buffer.len_lines();
            let changed = buffer.apply(insert_at(25_000, "x")).expect("insert in range");
            let rows = rows_to_refresh(&changed, before, buffer.len_lines(), visible.clone());
            assert_eq!(rows, vec![25_000]);
        }
    }

    #[test]
    fn enter_refreshes_the_changed_row_and_every_visible_row_below_it() {
        // Enter changes the line count, so the rows below shift text. The key is the line number, so they refresh.
        let mut buffer = numbered(50_000);
        let visible = visible_at_25000(buffer.len_lines());
        let before = buffer.len_lines();
        let changed = buffer.apply(insert_at(25_000, "\n")).expect("insert in range");
        let rows = rows_to_refresh(&changed, before, buffer.len_lines(), visible.clone());
        assert_eq!(rows.first(), Some(&25_000));
        assert!(rows.contains(&25_001));
        assert_eq!(rows.last(), Some(&(visible.end - 1)));
        assert!(rows.iter().all(|r| visible.contains(r)));
    }

    #[test]
    fn rows_outside_the_visible_range_are_never_returned() {
        let changed = Changed { lines: 0..10 };
        assert_eq!(rows_to_refresh(&changed, 5, 5, 20..30), Vec::<u32>::new());
        assert_eq!(rows_to_refresh(&changed, 5, 5, 8..30), vec![8, 9]);
        assert_eq!(rows_to_refresh(&changed, 5, 6, 0..3), vec![0, 1, 2]);
    }

    #[test]
    fn keystroke_path_p95_on_a_50000_line_buffer_is_within_the_native_bound() {
        // ED22 acceptance test 1 (native part): 1,000 keystrokes at line 25,000, each one `Buffer::apply` plus the
        // changed-row computation. The bound is the ED-B1 budget (8 ms) because the pure part alone must fit inside it;
        // the browser measurement of the full path is ED29 and is not part of this test.
        let mut buffer = numbered(50_000);
        let visible = visible_at_25000(buffer.len_lines());
        let mut samples = Vec::with_capacity(1_000);
        for _ in 0..1_000 {
            let before = buffer.len_lines();
            let start = Instant::now();
            let changed = buffer.apply(insert_at(25_000, "x")).expect("insert in range");
            let rows = rows_to_refresh(&changed, before, buffer.len_lines(), visible.clone());
            samples.push(start.elapsed().as_secs_f64() * 1_000.0);
            assert_ne!(rows.len(), 0);
        }
        samples.sort_by(f64::total_cmp);
        let p95 = samples[(samples.len() * 95 / 100).min(samples.len() - 1)];
        eprintln!("ED22 native keystroke p95 (apply + changed rows, 50,000 lines): {p95:.4} ms");
        assert!(p95 < 8.0, "native p95 {p95:.4} ms exceeds 8 ms");
    }

    #[test]
    fn view_hot_path_does_not_call_to_text_body() {
        // ED22 acceptance test 3 (source form): the keystroke path must not clone the buffer text. The count of
        // `to_text_body` calls cannot be instrumented from this crate, so the hot-path source is scanned instead.
        let view = include_str!("view.rs");
        assert!(!view.contains("to_text_body"), "view.rs must not call to_text_body on the keystroke path");
    }
}
