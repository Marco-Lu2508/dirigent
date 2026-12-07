//! Keyboard steps for a focused splitter. Pure: the component turns a key into a new ratio with these functions.

/// Ratio change per arrow key.
pub const STEP: f32 = 0.02;
/// Ratio change per arrow key with Shift.
pub const BIG_STEP: f32 = 0.10;

/// The ratio after an arrow key on a splitter, or `None` when the key is not an arrow of the split's axis.
///
/// `Right` and `Down` grow the first child; `Left` and `Up` shrink it. `Shift` moves by `BIG_STEP`. The result is
/// rounded to two decimals (so repeated steps do not drift) and clamped to 0.1..=0.9.
#[must_use]
pub fn key_step(ratio: f32, key: &str, shift: bool) -> Option<f32> {
    let delta = if shift { BIG_STEP } else { STEP };
    let signed = match key {
        "ArrowRight" | "ArrowDown" => delta,
        "ArrowLeft" | "ArrowUp" => -delta,
        _ => return None,
    };
    let next = ((ratio + signed) * 100.0).round() / 100.0;
    Some(next.clamp(0.1, 0.9))
}

/// Smallest and largest ratio a splitter takes (the contract range).
pub const MIN_RATIO: f32 = 0.1;
/// See `MIN_RATIO`.
pub const MAX_RATIO: f32 = 0.9;

/// The ratio for a pointer at `pos` along a split container that starts at `start` and is `size` long (all in CSS
/// pixels, along the split's axis). In a right-to-left horizontal split the first child sits at the right edge, so
/// pass `reversed = true` and the distance is measured from the far end. Clamped to 0.1..=0.9; a container with no
/// size gives `None`.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn ratio_from_pointer(pos: f64, start: f64, size: f64, reversed: bool) -> Option<f32> {
    if !size.is_finite() || size <= 0.0 || !pos.is_finite() {
        return None;
    }
    let raw = if reversed { (start + size - pos) / size } else { (pos - start) / size };
    // Truncation to f32 is fine: the value is a fraction in 0..=1 after clamping.
    Some((raw as f32).clamp(MIN_RATIO, MAX_RATIO))
}

/// A value for `aria-valuenow`: the ratio as a whole percent.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn percent(ratio: f32) -> u32 {
    // The ratio is clamped to 0.1..=0.9, so the product is in 10..=90.
    (ratio.clamp(MIN_RATIO, MAX_RATIO) * 100.0).round() as u32
}

/// The key that moves the splitter for a split of `axis`: only the two arrows along the axis (the cross arrows
/// belong to the page).
#[must_use]
pub fn key_for_axis(axis: dirigent_types::Axis, key: &str) -> bool {
    match axis {
        dirigent_types::Axis::Horizontal => matches!(key, "ArrowLeft" | "ArrowRight"),
        dirigent_types::Axis::Vertical => matches!(key, "ArrowUp" | "ArrowDown"),
    }
}
