//! The board camera (P4 PB14): pan translation and a clamped scale, with the world and screen mapping. Pure: no DOM,
//! tested natively in `tests/canvas_ui.rs`. Non-finite inputs are refused: the camera stays where it was.

/// Smallest scale the board shows.
pub const MIN_SCALE: f64 = 0.1;

/// Largest scale the board shows.
pub const MAX_SCALE: f64 = 4.0;

/// Largest pan offset in screen pixels, in either direction. Larger values are clamped so the layer stays in range.
pub const MAX_OFFSET: f64 = 1.0e7;

/// Clamps a scale to `[MIN_SCALE, MAX_SCALE]`. A non-finite scale is refused and gives `1.0`.
#[must_use]
pub fn clamp_scale(scale: f64) -> f64 {
    if scale.is_finite() { scale.clamp(MIN_SCALE, MAX_SCALE) } else { 1.0 }
}

/// Pan translation and scale of the board. The layer is drawn with `translate(tx, ty) scale(scale)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Horizontal offset of the world origin, in screen pixels.
    pub tx: f64,
    /// Vertical offset of the world origin, in screen pixels.
    pub ty: f64,
    /// Scale, always within `[MIN_SCALE, MAX_SCALE]`.
    pub scale: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self { tx: 0.0, ty: 0.0, scale: 1.0 }
    }
}

// The coordinates are `f64`, so the derive cannot provide `Eq`; `AppState` needs it. The camera only ever holds finite
// values (every method refuses non-finite input), so equality is reflexive.
impl Eq for Camera {}

/// Whether both coordinates are finite.
fn finite2(p: (f64, f64)) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

impl Camera {
    /// Maps a screen position (pixels of the board) to a world position (board units).
    #[must_use]
    pub fn screen_to_world(&self, screen: (f64, f64)) -> (f64, f64) {
        ((screen.0 - self.tx) / self.scale, (screen.1 - self.ty) / self.scale)
    }

    /// Maps a world position to the screen position it is drawn at. Used by the tests; the layer draws through
    /// [`Camera::transform_css`].
    #[allow(dead_code)]
    #[must_use]
    pub fn world_to_screen(&self, world: (f64, f64)) -> (f64, f64) {
        (world.0 * self.scale + self.tx, world.1 * self.scale + self.ty)
    }

    /// Moves the view by a screen delta. Refused (returns `self`) for a non-finite delta.
    #[must_use]
    pub fn pan(self, dx: f64, dy: f64) -> Self {
        if !finite2((dx, dy)) {
            return self;
        }
        Self {
            tx: (self.tx + dx).clamp(-MAX_OFFSET, MAX_OFFSET),
            ty: (self.ty + dy).clamp(-MAX_OFFSET, MAX_OFFSET),
            scale: self.scale,
        }
    }

    /// Sets the scale and keeps the world point under `pointer` (screen pixels) at the same screen position. Refused
    /// (returns `self`) for a non-finite pointer.
    #[must_use]
    pub fn zoom_at(self, pointer: (f64, f64), scale: f64) -> Self {
        if !finite2(pointer) {
            return self;
        }
        let world = self.screen_to_world(pointer);
        let next = clamp_scale(scale);
        Self {
            tx: (pointer.0 - world.0 * next).clamp(-MAX_OFFSET, MAX_OFFSET),
            ty: (pointer.1 - world.1 * next).clamp(-MAX_OFFSET, MAX_OFFSET),
            scale: next,
        }
    }

    /// The CSS `transform` of the layer for this camera.
    #[must_use]
    pub fn transform_css(&self) -> String {
        format!("translate({}px, {}px) scale({})", self.tx, self.ty, self.scale)
    }
}
