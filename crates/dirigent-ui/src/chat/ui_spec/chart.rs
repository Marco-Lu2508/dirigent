//! `chart` node (P4 PB21): bar, line and pie charts as inline SVG built from numbers. The scaling is pure and tested
//! natively; the component only turns the numbers into attribute strings and text nodes. A value that is not finite
//! has no height and no point; it is counted in a note.

use std::f64::consts::{FRAC_PI_2, TAU};

use dirigent_types::ui_spec::ChartKind;
use leptos::prelude::*;

/// Width of the SVG viewport.
pub const VIEW_W: f64 = 300.0;
/// Height of the SVG viewport.
pub const VIEW_H: f64 = 120.0;

/// One bar, measured from the top of the plot area (y grows downwards).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// Top edge of the bar.
    pub top: f64,
    /// Height of the bar; never negative, never NaN.
    pub height: f64,
}

/// Divides every finite value by the largest magnitude, so results lie in [-1, 1] and no step can overflow.
/// Non-finite values become `None`; an all-zero input stays zero.
fn normalized(values: &[f64]) -> Vec<Option<f64>> {
    let scale = values.iter().filter(|v| v.is_finite()).map(|v| v.abs()).fold(0.0_f64, f64::max);
    values
        .iter()
        .map(|&v| {
            if !v.is_finite() {
                None
            } else if scale <= 0.0 {
                Some(0.0)
            } else {
                Some(v / scale)
            }
        })
        .collect()
}

/// Scales values to bars in a plot `plot_height` tall. The zero line sits where zero falls between the lowest and
/// highest value, so negative values hang below it. A non-finite value gets zero height on the zero line.
#[must_use]
pub fn bars(values: &[f64], plot_height: f64) -> Vec<Bar> {
    let norm = normalized(values);
    let hi = norm.iter().flatten().copied().fold(0.0_f64, f64::max);
    let lo = norm.iter().flatten().copied().fold(0.0_f64, f64::min);
    let span = hi - lo;
    let scale = if span > 0.0 { plot_height / span } else { 0.0 };
    let zero = hi * scale;
    norm.iter()
        .map(|n| match *n {
            Some(v) if v >= 0.0 => Bar { top: zero - v * scale, height: v * scale },
            Some(v) => Bar { top: zero, height: -v * scale },
            None => Bar { top: zero, height: 0.0 },
        })
        .collect()
}

/// Points of a line through the finite values. `x` spreads the value indexes over `width`; `y` is 0 at the top
/// for the highest value and `height` at the bottom for the lowest. Non-finite values have no point.
#[must_use]
pub fn line_points(values: &[f64], width: f64, height: f64) -> Vec<(f64, f64)> {
    let norm = normalized(values);
    let lo = norm.iter().flatten().copied().fold(f64::INFINITY, f64::min);
    let hi = norm.iter().flatten().copied().fold(f64::NEG_INFINITY, f64::max);
    if lo > hi {
        return Vec::new();
    }
    let span = hi - lo;
    let count = values.len();
    norm.iter()
        .enumerate()
        .filter_map(|(i, n)| {
            let n = (*n)?;
            let x = if count <= 1 { width / 2.0 } else { index_f64(i) * width / index_f64(count - 1) };
            let y = if span > 0.0 { height - (n - lo) / span * height } else { height / 2.0 };
            Some((x, y))
        })
        .collect()
}

/// SVG path of each non-empty pie slice, with the index of its value. Negative and non-finite values are no slice.
#[must_use]
pub fn pie_paths(values: &[f64], cx: f64, cy: f64, r: f64) -> Vec<(usize, String)> {
    let weights: Vec<f64> = normalized(values).iter().map(|n| n.unwrap_or(0.0).max(0.0)).collect();
    let total: f64 = weights.iter().sum();
    if total <= 0.0 {
        return Vec::new();
    }
    let mut start = -FRAC_PI_2;
    let mut out = Vec::new();
    for (i, weight) in weights.iter().enumerate() {
        if *weight <= 0.0 {
            continue;
        }
        let frac = weight / total;
        let end = start + frac * TAU;
        out.push((i, slice_path(cx, cy, r, start, end, frac)));
        start = end;
    }
    out
}

/// Path of one pie slice from angle `start` to `end`. A full turn is drawn as two half arcs, because one arc cannot
/// start and end at the same point.
fn slice_path(cx: f64, cy: f64, r: f64, start: f64, end: f64, frac: f64) -> String {
    if frac >= 1.0 {
        return format!(
            "M {} {} A {} {} 0 1 0 {} {} A {} {} 0 1 0 {} {} Z",
            num(cx + r),
            num(cy),
            num(r),
            num(r),
            num(cx - r),
            num(cy),
            num(r),
            num(r),
            num(cx + r),
            num(cy),
        );
    }
    let (x0, y0) = (cx + r * start.cos(), cy + r * start.sin());
    let (x1, y1) = (cx + r * end.cos(), cy + r * end.sin());
    let large = u8::from(frac > 0.5);
    format!(
        "M {} {} L {} {} A {} {} 0 {large} 1 {} {} Z",
        num(cx),
        num(cy),
        num(x0),
        num(y0),
        num(r),
        num(r),
        num(x1),
        num(y1),
    )
}

/// A count or index as `f64`. Counts above `u32::MAX` are clamped; no chart is that large (the parser caps nodes).
fn index_f64(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Formats a coordinate for an SVG attribute.
fn num(v: f64) -> String {
    format!("{v:.2}")
}

fn kind_name(kind: ChartKind) -> &'static str {
    match kind {
        ChartKind::Bar => "bar",
        ChartKind::Line => "line",
        ChartKind::Pie => "pie",
    }
}

fn bar_plot(labels: &[String], values: &[f64]) -> impl IntoView {
    let slot = VIEW_W / index_f64(values.len().max(1));
    bars(values, VIEW_H)
        .into_iter()
        .enumerate()
        .map(|(i, bar)| {
            let x = index_f64(i) * slot + slot * 0.2;
            let title = labels.get(i).cloned().unwrap_or_default();
            view! {
                <rect class="ui-chart-bar" x=num(x) y=num(bar.top) width=num(slot * 0.6) height=num(bar.height)>
                    <title>{title}</title>
                </rect>
            }
        })
        .collect_view()
}

fn line_plot(values: &[f64]) -> impl IntoView {
    let points = line_points(values, VIEW_W, VIEW_H)
        .into_iter()
        .map(|(x, y)| format!("{},{}", num(x), num(y)))
        .collect::<Vec<_>>()
        .join(" ");
    view! { <polyline class="ui-chart-line" points=points /> }
}

fn pie_plot(labels: &[String], values: &[f64]) -> impl IntoView {
    let radius = VIEW_H / 2.0 - 4.0;
    pie_paths(values, VIEW_W / 2.0, VIEW_H / 2.0, radius)
        .into_iter()
        .map(|(i, d)| {
            let title = labels.get(i).cloned().unwrap_or_default();
            view! { <path class="ui-chart-slice" d=d><title>{title}</title></path> }
        })
        .collect_view()
}

/// A chart of labelled values as inline SVG.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn ChartNode(chart: ChartKind, labels: Vec<String>, values: Vec<f64>) -> impl IntoView {
    let skipped = values.iter().filter(|v| !v.is_finite()).count();
    let note = (skipped > 0).then(|| {
        view! { <p class="ui-chart-note">{format!("{skipped} value(s) are not finite and are not drawn.")}</p> }
    });
    let plot: AnyView = match chart {
        ChartKind::Bar => bar_plot(&labels, &values).into_any(),
        ChartKind::Line => line_plot(&values).into_any(),
        ChartKind::Pie => pie_plot(&labels, &values).into_any(),
    };
    let label = format!("{} chart with {} values", kind_name(chart), values.len());
    view! {
        <figure class="ui-chart">
            {note}
            <svg class="ui-chart-svg" viewBox=format!("0 0 {VIEW_W} {VIEW_H}") role="img" aria-label=label>
                {plot}
            </svg>
        </figure>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOT: f64 = 100.0;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn empty_values_give_no_bars_or_points() {
        assert_eq!(bars(&[], PLOT).len(), 0);
        assert_eq!(line_points(&[], VIEW_W, PLOT).len(), 0);
        assert_eq!(pie_paths(&[], 0.0, 0.0, 1.0).len(), 0);
    }

    #[test]
    fn one_point_fills_the_plot() {
        let b = bars(&[5.0], PLOT);
        assert_eq!(b.len(), 1);
        assert!(close(b[0].height, PLOT));
        assert!(close(b[0].top, 0.0));
    }

    #[test]
    fn all_equal_values_fill_the_plot() {
        let b = bars(&[4.0, 4.0, 4.0], PLOT);
        assert_eq!(b.len(), 3);
        assert!(b.iter().all(|bar| close(bar.height, PLOT) && close(bar.top, 0.0)));
    }

    #[test]
    fn all_zero_values_have_no_height() {
        let b = bars(&[0.0, 0.0], PLOT);
        assert!(b.iter().all(|bar| close(bar.height, 0.0)));
    }

    #[test]
    fn negative_values_hang_below_the_zero_line() {
        // Range -2..4: the zero line sits at 4/6 of the plot; -2 is a third of the plot below it.
        let b = bars(&[-2.0, 4.0], PLOT);
        let zero = PLOT * 4.0 / 6.0;
        assert!(close(b[0].top, zero));
        assert!(close(b[0].height, PLOT / 3.0));
        assert!(close(b[1].top, 0.0));
        assert!(close(b[1].height, zero));
    }

    #[test]
    fn huge_values_stay_finite_and_inside_the_plot() {
        let b = bars(&[f64::MAX, -f64::MAX, 1.0], PLOT);
        for bar in &b {
            assert!(bar.height.is_finite() && bar.top.is_finite());
            assert!((0.0..=PLOT + 1e-9).contains(&bar.height));
        }
        // Range -1..1 after scaling: the maximum is half the plot above the zero line.
        assert!(close(b[0].height, PLOT / 2.0));
    }

    #[test]
    fn nan_value_is_a_zero_height_bar() {
        let b = bars(&[1.0, f64::NAN, 3.0], PLOT);
        assert_eq!(b.len(), 3);
        assert!(close(b[1].height, 0.0));
        assert!(close(b[2].height, PLOT));
    }

    #[test]
    fn line_skips_non_finite_points() {
        let pts = line_points(&[1.0, f64::NAN, 3.0], 300.0, PLOT);
        assert_eq!(pts.len(), 2);
        assert!(close(pts[0].0, 0.0) && close(pts[0].1, PLOT));
        assert!(close(pts[1].0, 300.0) && close(pts[1].1, 0.0));
    }

    #[test]
    fn pie_has_one_slice_per_positive_value() {
        let slices = pie_paths(&[1.0, 1.0], 150.0, 60.0, 56.0);
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].0, 0);
        assert_eq!(slices[1].0, 1);
    }

    #[test]
    fn pie_ignores_negative_values() {
        let slices = pie_paths(&[-1.0, 3.0], 150.0, 60.0, 56.0);
        assert_eq!(slices.len(), 1);
        assert_eq!(slices[0].0, 1);
        assert!(slices[0].1.contains("A 56.00 56.00 0 1 0"));
    }
}
