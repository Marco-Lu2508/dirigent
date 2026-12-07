//! Annotate mode of the browser pane: a drag draws a box, a note field takes the text, and submit posts the annotation
//! to the `PB9b` route with the agent session id. The draft checks mirror the server limits (`dirigent-browser`
//! `annotate.rs`: 2,000 note characters, 50 pending annotations per agent session, finite box inside the viewport).

use dirigent_types::Rect;

/// Note length limit in characters, as the server enforces it.
pub const MAX_NOTE_CHARS: usize = 2_000;

/// Pending annotations per agent session, as the server enforces it.
pub const MAX_PENDING: usize = 50;

/// Why a draft cannot be submitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftError {
    /// The session already holds the maximum number of pending annotations.
    TooMany,
    /// The note is longer than [`MAX_NOTE_CHARS`] characters.
    NoteTooLong,
    /// The note holds a control character other than newline or tab.
    NoteControl,
    /// The box has a non-finite value, no area, or lies outside the viewport.
    BoxInvalid,
}

impl DraftError {
    /// Short text for the user. Fixed strings only; no page text.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::TooMany => "This session already has 50 pending annotations.",
            Self::NoteTooLong => "The note is longer than 2,000 characters.",
            Self::NoteControl => "The note has a control character.",
            Self::BoxInvalid => "The box is outside the page.",
        }
    }
}

/// Checks a draft before it is sent. `pending` is the count of annotations already held for the agent session.
///
/// # Errors
///
/// The first failing check, in the order of [`DraftError`].
pub fn validate_draft(
    pending: usize,
    note: &str,
    rect: &Rect,
    viewport: (f64, f64),
) -> Result<(), DraftError> {
    if pending >= MAX_PENDING {
        return Err(DraftError::TooMany);
    }
    if note.chars().count() > MAX_NOTE_CHARS {
        return Err(DraftError::NoteTooLong);
    }
    if note.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(DraftError::NoteControl);
    }
    if !box_inside(rect, viewport) {
        return Err(DraftError::BoxInvalid);
    }
    Ok(())
}

/// A box drawn by a drag, from the pointer positions in CSS pixels. Corners may come in any order.
#[must_use]
pub fn rect_from_drag(start: (f64, f64), end: (f64, f64)) -> Rect {
    Rect {
        x: start.0.min(end.0),
        y: start.1.min(end.1),
        w: (start.0 - end.0).abs(),
        h: (start.1 - end.1).abs(),
    }
}

/// Whether every value is finite, the box has area, and the whole box lies inside the viewport.
#[must_use]
pub fn box_inside(rect: &Rect, viewport: (f64, f64)) -> bool {
    let finite = [rect.x, rect.y, rect.w, rect.h].iter().all(|v| v.is_finite());
    finite
        && rect.w > 0.0
        && rect.h > 0.0
        && rect.x >= 0.0
        && rect.y >= 0.0
        && rect.x + rect.w <= viewport.0
        && rect.y + rect.h <= viewport.1
}
