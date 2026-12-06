//! Line-number gutter. Numbers are shown only for rows of the visible range; the width grows with the digit count
//! of `len_lines()`. Pure functions are tested natively; the component is compiled for wasm32.

use std::ops::Range;

use leptos::prelude::*;

use super::cursors::CELL_WIDTH_PX;
use super::viewport::LINE_HEIGHT_PX;

/// Decimal digits of `total`, at least 1.
#[must_use]
pub fn digit_count(total: u32) -> u32 {
    total.max(1).ilog10() + 1
}

/// Width of the gutter in CSS pixels for a document of `total` lines: the digits plus one cell of gap.
#[must_use]
pub fn gutter_width_px(total: u32, cell_width: f64) -> f64 {
    (f64::from(digit_count(total)) + 1.0) * cell_width
}

/// Labels `(line, text)` for the lines of `range` that exist in a document of `total` lines. Numbers are 1-based and
/// right-aligned to the digit count of `total`.
#[must_use]
pub fn gutter_labels(range: Range<u32>, total: u32) -> Vec<(u32, String)> {
    let width = usize::try_from(digit_count(total)).unwrap_or(usize::MAX);
    range
        .filter(|line| *line < total)
        .map(|line| (line, format!("{:>width$}", line.saturating_add(1))))
        .collect()
}

/// Gutter labels of the visible rows. Sits at the left edge of the content, outside the text column.
#[component]
pub fn Gutter(#[prop(into)] range: Signal<Range<u32>>, #[prop(into)] total: Signal<u32>) -> impl IntoView {
    move || {
        let count = total.get();
        let width = gutter_width_px(count, CELL_WIDTH_PX);
        gutter_labels(range.get(), count)
            .into_iter()
            .map(|(line, label)| {
                let top = f64::from(line) * LINE_HEIGHT_PX;
                view! {
                    <div
                        class="ed-gutter-num"
                        aria-hidden="true"
                        style=format!(
                            "position:absolute;pointer-events:none;white-space:pre;text-align:right;left:-{width}px;width:{}px;top:{top}px;height:{LINE_HEIGHT_PX}px",
                            width - CELL_WIDTH_PX
                        )
                    >
                        {label}
                    </div>
                }
            })
            .collect_view()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fifty_thousand_lines_show_five_digits() {
        // Acceptance test 4 (native form). 50,000 lines in the rope: the width comes from that count.
        assert_eq!(digit_count(50_000), 5);
        assert_eq!(gutter_labels(49_999..50_000, 50_000), vec![(49_999, "50000".to_owned())]);
    }

    #[test]
    fn nine_lines_show_one_digit() {
        // Acceptance test 4: a 9-line buffer without a trailing break has len_lines() == 9.
        assert_eq!(digit_count(9), 1);
        assert_eq!(gutter_labels(0..9, 9)[0], (0, "1".to_owned()));
    }

    #[test]
    fn digit_count_is_at_least_one_and_grows_at_powers_of_ten() {
        assert_eq!(digit_count(0), 1);
        assert_eq!(digit_count(10), 2);
        assert_eq!(digit_count(99), 2);
        assert_eq!(digit_count(100), 3);
    }

    #[test]
    fn labels_are_right_aligned_and_only_for_visible_existing_lines() {
        // Rows 8..12 of a 10-line document: lines 8 and 9 exist; 10 and 11 are past the end.
        let labels = gutter_labels(8..12, 10);
        assert_eq!(labels, vec![(8, " 9".to_owned()), (9, "10".to_owned())]);
    }

    #[test]
    fn gutter_width_grows_with_the_digits() {
        assert!(gutter_width_px(50_000, CELL_WIDTH_PX) > gutter_width_px(9, CELL_WIDTH_PX));
        assert_eq!(gutter_width_px(9, 10.0), 20.0);
    }
}
