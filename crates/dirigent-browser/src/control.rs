//! Takeover state of the browser service (P4 PB8): which sessions the user drives by hand, and the pointer check.
//!
//! The flag lives here; [`crate::service::BrowserService`] reads it before every agent action and before every user
//! input, and emits the `Takeover` event on each change.

use std::collections::HashSet;

use dirigent_types::SessionId;

use crate::error::BrowserError;

/// The sessions whose browser the user has taken over.
#[derive(Debug, Default)]
pub struct Takeovers {
    on: HashSet<SessionId>,
}

impl Takeovers {
    /// Whether the user has taken over the browser of `session`.
    #[must_use]
    pub fn is_on(&self, session: &SessionId) -> bool {
        self.on.contains(session)
    }

    /// Sets the flag of `session`. Returns `true` when the flag changed, so a repeated call emits nothing.
    pub fn set(&mut self, session: &SessionId, on: bool) -> bool {
        if on { self.on.insert(session.clone()) } else { self.on.remove(session) }
    }
}

/// Checks a pointer position: both coordinates finite and inside the viewport `[0, width) x [0, height)`.
///
/// # Errors
///
/// [`BrowserError::Invalid`] when a coordinate is not finite or lies outside the viewport.
pub fn validate_cursor(x: f64, y: f64, viewport: (f64, f64)) -> Result<(), BrowserError> {
    if !(x.is_finite() && y.is_finite()) {
        return Err(BrowserError::Invalid("cursor position must be finite".to_owned()));
    }
    let (width, height) = viewport;
    if x < 0.0 || y < 0.0 || x >= width || y >= height {
        return Err(BrowserError::Invalid("cursor position is outside the viewport".to_owned()));
    }
    Ok(())
}
