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
