//! Pure choices of the forge lists (UIW1): which project "Create task" uses, and whether a scroll position is far enough from the
//! last stored one to re-render the list. Native-tested in `tests/forge_list.rs`.

use dirigent_types::ProjectId;

/// Scroll positions closer than this, in pixels, to the last stored one do not re-render the list (one row height).
pub const SCROLL_STEP_PX: usize = 32;

/// The project "Create task" uses: `chosen` when the configured list still holds it, else the first configured project.
/// `None` when no project is configured.
#[must_use]
pub fn selected_project(projects: &[ProjectId], chosen: Option<&ProjectId>) -> Option<ProjectId> {
    chosen.filter(|id| projects.contains(*id)).or_else(|| projects.first()).cloned()
}

/// Whether a scroll position of `new` pixels should replace the stored position `last`.
#[must_use]
pub fn should_update(last: usize, new: usize) -> bool {
    last.abs_diff(new) >= SCROLL_STEP_PX
}

/// The scroll offset in whole pixels for a DOM `scrollTop`. Negative, NaN, infinite and out-of-range values read as zero.
#[must_use]
// The range check makes the cast exact: the value is a whole number in 0..=u32::MAX, which fits `usize` on every target.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn scroll_px(top: f64) -> usize {
    let rounded = top.floor();
    if rounded.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&rounded) {
        rounded as usize
    } else {
        0
    }
}
