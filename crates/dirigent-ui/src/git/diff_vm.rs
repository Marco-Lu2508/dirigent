//! View model of the diff view: fixed-height row windowing, span splitting, row text, layout helpers and image
//! data URLs. Pure functions, unit-tested natively.

// The row text, the image URL and the split helpers have no caller in the app until the Changes tab (GIT27) and the
// log tab (GIT28) mount the diff view; the tests still exercise them.
#![allow(dead_code)]

use std::ops::Range;

use dirigent_diff::layout::RowView;
use dirigent_types::{BlobContent, DiffViewMode, FileDiff, LineKind, Span};

/// Height of one diff row in CSS pixels. The windowing arithmetic depends on it; the CSS must match.
pub const ROW_HEIGHT_PX: f64 = 20.0;
/// Rows mounted above and below the viewport.
pub const OVERSCAN: usize = 10;
/// Upper bound of mounted rows, whatever the viewport height.
pub const MAX_MOUNTED_ROWS: usize = 120;
/// Diffs with more rows than this start collapsed inside tool cards.
const COLLAPSE_ROWS: usize = 400;

/// Rows to mount for a scroll position and viewport height, with overscan.
///
/// Pure arithmetic: `total` is never allocated. The length never exceeds [`MAX_MOUNTED_ROWS`].
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // floor/ceil of a bounded pixel count
pub fn visible_rows(total: usize, scroll_top: f64, viewport: f64) -> Range<usize> {
    if total == 0 {
        return 0..0;
    }
    let scroll = if scroll_top.is_finite() { scroll_top.max(0.0) } else { 0.0 };
    let height = if viewport.is_finite() { viewport.max(0.0) } else { 0.0 };
    let first = ((scroll / ROW_HEIGHT_PX).floor() as usize).min(total - 1);
    let visible = (height / ROW_HEIGHT_PX).ceil() as usize;
    let start = first.saturating_sub(OVERSCAN);
    let mut end = first.saturating_add(visible).saturating_add(OVERSCAN).min(total);
    if end - start > MAX_MOUNTED_ROWS {
        end = start + MAX_MOUNTED_ROWS;
    }
    start..end
}

/// Heights in CSS pixels of the empty space above and below the mounted rows.
#[must_use]
#[allow(clippy::cast_precision_loss)] // row counts stay far below 2^53
pub fn spacers(total: usize, range: &Range<usize>) -> (f64, f64) {
    let top = range.start as f64 * ROW_HEIGHT_PX;
    let bottom = total.saturating_sub(range.end) as f64 * ROW_HEIGHT_PX;
    (top, bottom)
}

/// The row as plain text: `+` added, `-` removed, a space for context, hunk headers verbatim.
/// A split row shows its right (new) cell, or the left one when the right is empty.
#[must_use]
pub fn row_text(row: &RowView) -> String {
    match row {
        RowView::HunkHeader { text } => text.clone(),
        RowView::Inline { kind, text, .. } => format!("{}{text}", prefix(*kind)),
        RowView::Split { left, right } => match (right, left) {
            (Some(cell), _) | (None, Some(cell)) => format!("{}{}", prefix(cell.kind), cell.text),
            (None, None) => String::new(),
        },
    }
}

fn prefix(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Added => "+",
        LineKind::Removed => "-",
        LineKind::Context => " ",
    }
}

/// Splits `text` into pieces `(text, marked)`; `marked` is true inside a span.
///
/// Spans that are empty, out of range, off a char boundary or overlapping an earlier span are skipped, so no
/// character is ever split. Empty pieces are dropped.
#[must_use]
pub fn split_by_spans(text: &str, spans: &[Span]) -> Vec<(String, bool)> {
    let mut ranges: Vec<(usize, usize)> = spans
        .iter()
        .map(|s| {
            (usize::try_from(s.start).unwrap_or(usize::MAX), usize::try_from(s.end).unwrap_or(usize::MAX))
        })
        .filter(|&(a, b)| a < b && b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b))
        .collect();
    ranges.sort_unstable();
    let mut out = Vec::new();
    let mut pos = 0usize;
    for (a, b) in ranges {
        if a < pos {
            continue;
        }
        push_piece(&mut out, &text[pos..a], false);
        push_piece(&mut out, &text[a..b], true);
        pos = b;
    }
    push_piece(&mut out, &text[pos..], false);
    out
}

fn push_piece(out: &mut Vec<(String, bool)>, part: &str, marked: bool) {
    if !part.is_empty() {
        out.push((part.to_owned(), marked));
    }
}

/// Id of the hunk whose header row is `header` (as `layout::window_rows` renders it), if any.
#[must_use]
pub fn hunk_id_for_header(file: &FileDiff, header: &str) -> Option<u32> {
    file.hunks
        .iter()
        .find(|hunk| {
            let prefix = format!(
                "@@ -{},{} +{},{} @@",
                hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
            );
            header == prefix || header.strip_prefix(&prefix).is_some_and(|rest| rest.starts_with(' '))
        })
        .map(|hunk| hunk.id)
}

/// True when a diff of `row_count` rows starts collapsed in a tool card.
#[must_use]
pub fn collapsed(row_count: usize) -> bool {
    row_count > COLLAPSE_ROWS
}

/// The other layout: split becomes inline and inline becomes split.
#[must_use]
pub fn mode_toggle(mode: DiffViewMode) -> DiffViewMode {
    match mode {
        DiffViewMode::Split => DiffViewMode::Inline,
        DiffViewMode::Inline => DiffViewMode::Split,
    }
}

/// A `data:` URL for an image blob. Only the raster types the server returns; SVG is never embedded.
#[must_use]
pub fn data_url(blob: &BlobContent) -> Option<String> {
    let mime = blob.mime.as_deref()?;
    if !matches!(mime, "image/png" | "image/jpeg" | "image/gif" | "image/webp") {
        return None;
    }
    let data = blob.image_base64.as_deref().filter(|data| !data.is_empty())?;
    Some(format!("data:{mime};base64,{data}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(mime: Option<&str>, data: Option<&str>) -> BlobContent {
        BlobContent {
            path: "logo.png".into(),
            size: 4,
            binary: true,
            truncated: false,
            text: None,
            image_base64: data.map(str::to_owned),
            mime: mime.map(str::to_owned),
        }
    }

    fn inline(kind: LineKind, text: &str) -> RowView {
        RowView::Inline { kind, old_no: None, new_no: None, text: text.to_owned(), spans: Vec::new() }
    }

    #[test]
    fn visible_rows_start_with_overscan() {
        assert_eq!(visible_rows(10_000, 0.0, 600.0), 0..40);
    }

    #[test]
    fn visible_rows_far_down_stay_small_and_centred() {
        let range = visible_rows(10_000, 100_000.0, 600.0);
        assert!(range.len() <= 50, "len {}", range.len());
        assert!(range.contains(&5_000));
    }

    #[test]
    fn visible_rows_never_mount_more_than_the_cap() {
        let mut scroll = 0.0;
        while scroll < 300_000.0 {
            for viewport in [0.0, 600.0, 2_000.0, 4_000.0] {
                let range = visible_rows(10_000, scroll, viewport);
                assert!(range.len() <= MAX_MOUNTED_ROWS, "scroll {scroll} viewport {viewport}");
                assert!(range.end <= 10_000);
            }
            scroll += 7_300.0;
        }
    }

    #[test]
    #[allow(clippy::cast_precision_loss)] // test row counts are small
    fn spacers_plus_mounted_rows_equal_the_whole_diff() {
        for total in [1usize, 40, 10_000] {
            for scroll in [0.0, 150.0, 99_000.0] {
                let range = visible_rows(total, scroll, 600.0);
                let (top, bottom) = spacers(total, &range);
                let mounted = range.len() as f64 * ROW_HEIGHT_PX;
                assert!((top + mounted + bottom - total as f64 * ROW_HEIGHT_PX).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn split_by_spans_marks_the_range() {
        let pieces = split_by_spans("let x = 1;", &[Span { start: 4, end: 5 }]);
        assert_eq!(
            pieces,
            vec![("let ".to_owned(), false), ("x".to_owned(), true), (" = 1;".to_owned(), false)]
        );
    }

    #[test]
    fn split_by_spans_never_splits_a_multibyte_char() {
        // "é" is two bytes (0..2); the span 1..3 starts inside it and must be ignored.
        let pieces = split_by_spans("é a", &[Span { start: 1, end: 3 }, Span { start: 0, end: 2 }]);
        assert_eq!(pieces, vec![("é".to_owned(), true), (" a".to_owned(), false)]);
    }

    #[test]
    fn row_text_has_sign_prefix_and_keeps_html_literal() {
        assert_eq!(row_text(&inline(LineKind::Added, "foo")), "+foo");
        assert_eq!(row_text(&inline(LineKind::Removed, "bar")), "-bar");
        assert_eq!(row_text(&inline(LineKind::Context, "baz")), " baz");
        assert_eq!(row_text(&inline(LineKind::Added, "<b>x</b>")), "+<b>x</b>");
        let header = RowView::HunkHeader { text: "@@ -1,2 +1,2 @@ fn f()".into() };
        assert_eq!(row_text(&header), "@@ -1,2 +1,2 @@ fn f()");
    }

    #[test]
    fn collapsed_starts_above_400_rows() {
        assert!(!collapsed(400));
        assert!(collapsed(401));
    }

    #[test]
    fn mode_toggle_swaps_the_layout() {
        assert_eq!(mode_toggle(DiffViewMode::Split), DiffViewMode::Inline);
        assert_eq!(mode_toggle(mode_toggle(DiffViewMode::Split)), DiffViewMode::Split);
    }

    #[test]
    fn data_url_only_for_raster_images_with_data() {
        assert_eq!(
            data_url(&blob(Some("image/png"), Some("AAAA"))).as_deref(),
            Some("data:image/png;base64,AAAA")
        );
        assert_eq!(data_url(&blob(Some("image/svg+xml"), Some("PHN2Zz4="))), None);
        assert_eq!(data_url(&blob(Some("image/png"), None)), None);
        assert_eq!(data_url(&blob(None, Some("AAAA"))), None);
    }

    #[test]
    fn window_rows_of_a_large_diff_is_fast_in_both_modes() {
        let lines = |changed: bool| -> Vec<String> {
            (0..10_000)
                .map(|i| if changed && i % 3 == 0 { format!("changed {i}\n") } else { format!("line {i}\n") })
                .collect()
        };
        let old = lines(false).concat();
        let new = lines(true).concat();
        let opts = dirigent_diff::build::DiffOptions::default();
        let file = dirigent_diff::build::diff_texts(&old, &new, "big.txt", "big.txt", &opts);
        for mode in [DiffViewMode::Split, DiffViewMode::Inline] {
            let started = std::time::Instant::now();
            let rows = dirigent_diff::layout::window_rows(&file, mode, 5_000, 80, true);
            assert!(!rows.is_empty() && rows.len() <= 80, "rows {}", rows.len());
            assert!(
                started.elapsed() < std::time::Duration::from_secs(1),
                "{mode:?} took {:?}",
                started.elapsed()
            );
        }
    }
}
