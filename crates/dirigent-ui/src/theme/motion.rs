//! Reduced motion (P5 look, decision D9). The effective motion is the user's setting OR the operating-system
//! preference; when either asks for less motion, `--motion` is `0s`, otherwise it is the value of the active theme.
//!
//! Pure functions only: the DOM part (reading `prefers-reduced-motion`, writing the inline `--motion`) lives in
//! `mod.rs`. The catalogue is reached through `super::catalog`, so the test crate can include this file by path.

use super::catalog::{THEMES, TOKEN_NAMES};

/// Value of `--motion` when reduced motion is in effect.
pub const REDUCED_MOTION: &str = "0s";

/// Index of the `motion` token: it is the last one of [`TOKEN_NAMES`].
const MOTION_INDEX: usize = TOKEN_NAMES.len() - 1;

/// Whether reduced motion applies: the appearance setting or the operating-system preference asks for it.
#[must_use]
pub fn effective_reduced(setting: bool, os_prefers_reduce: bool) -> bool {
    setting || os_prefers_reduce
}

/// The `--motion` value for `theme` (a catalogue name; anything else uses the `light` value) and the reduced flag.
#[must_use]
pub fn motion_for(theme: &str, reduced: bool) -> &'static str {
    if reduced {
        return REDUCED_MOTION;
    }
    THEMES
        .iter()
        .find(|candidate| candidate.name == theme)
        .map_or(THEMES[0].values[MOTION_INDEX], |candidate| candidate.values[MOTION_INDEX])
}
