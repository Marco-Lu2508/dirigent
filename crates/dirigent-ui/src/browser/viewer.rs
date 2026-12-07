//! The frame viewer of the browser pane (P4 PB11). The pure parts are here and tested natively: the aspect-fit mapping,
//! the cursor scaling, the frame size policy and the frame pacer. The component only renders what they return.
//!
//! Frames are shown as a `data:` URL built from the base64 JPEG the server sends. No blob, no extra crate.

use leptos::prelude::*;

use super::state::BrowserState;
use crate::app::Ctx;

/// Largest frame the UI keeps, in decoded bytes. A larger frame is dropped and a notice is shown.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Smallest plausible JPEG: the start-of-image and end-of-image markers. Shorter payloads are ignored silently.
pub const MIN_FRAME_BYTES: usize = 4;

/// Zoom bounds of the viewer.
pub const ZOOM_MIN: f64 = 0.25;
/// Zoom bounds of the viewer.
pub const ZOOM_MAX: f64 = 4.0;

/// What the viewer does with an incoming frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDecision {
    /// The frame is shown.
    Paint,
    /// The frame is too short to be a JPEG; it is ignored without a notice.
    Ignore,
    /// The frame is above [`MAX_FRAME_BYTES`]; it is dropped and the notice is set.
    TooLarge,
}

/// Decoded byte length of a base64 string, computed without decoding it.
#[must_use]
pub fn decoded_len(b64: &str) -> usize {
    let n = b64.len();
    if n == 0 {
        return 0;
    }
    let padding = n - b64.trim_end_matches('=').len();
    ((n * 3) / 4).saturating_sub(padding)
}

/// The size policy of a frame of `len` decoded bytes.
#[must_use]
pub fn decide(len: usize) -> FrameDecision {
    if len < MIN_FRAME_BYTES {
        FrameDecision::Ignore
    } else if len > MAX_FRAME_BYTES {
        FrameDecision::TooLarge
    } else {
        FrameDecision::Paint
    }
}

/// Clamps a zoom factor to [`ZOOM_MIN`, `ZOOM_MAX`]. A NaN or infinite zoom becomes 1.0.
#[must_use]
pub fn clamp_zoom(zoom: f64) -> f64 {
    if !zoom.is_finite() {
        return 1.0;
    }
    zoom.clamp(ZOOM_MIN, ZOOM_MAX)
}

/// Aspect-fit: the displayed size of an image of `natural` pixels inside a box of `boxed` CSS pixels. Returns `None`
/// for a zero natural size, a non-finite or non-positive box.
#[must_use]
pub fn fit(natural: (u32, u32), boxed: (f64, f64)) -> Option<(f64, f64)> {
    let (nw, nh) = (f64::from(natural.0), f64::from(natural.1));
    let (bw, bh) = boxed;
    if natural.0 == 0 || natural.1 == 0 || !bw.is_finite() || !bh.is_finite() || bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    let scale = (bw / nw).min(bh / nh);
    Some((nw * scale, nh * scale))
}

/// Maps a pointer position in natural (frame) pixels to the displayed size. `None` for a zero natural size, a
/// non-finite coordinate, a coordinate outside the natural image, or a non-finite or negative displayed size.
#[must_use]
pub fn scale_cursor(pos: (f64, f64), natural: (u32, u32), displayed: (f64, f64)) -> Option<(f64, f64)> {
    let (x, y) = pos;
    if natural.0 == 0 || natural.1 == 0 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    let (nw, nh) = (f64::from(natural.0), f64::from(natural.1));
    if x < 0.0 || y < 0.0 || x > nw || y > nh {
        return None;
    }
    let (dw, dh) = displayed;
    if !dw.is_finite() || !dh.is_finite() || dw < 0.0 || dh < 0.0 {
        return None;
    }
    Some((x * dw / nw, y * dh / nh))
}

/// Frame pacing with a drop policy: one frame is painted at a time; a frame that arrives while the previous one is
/// still being decoded replaces the waiting one. Nothing queues, so a slow screen costs frames, not memory.
#[derive(Debug)]
pub struct Pacer<T> {
    busy: bool,
    waiting: Option<T>,
    dropped: u64,
}

impl<T> Default for Pacer<T> {
    fn default() -> Self {
        Self { busy: false, waiting: None, dropped: 0 }
    }
}

impl<T> Pacer<T> {
    /// Offers a frame. Returns it when it may be painted now; otherwise it waits and replaces any earlier waiting frame.
    pub fn offer(&mut self, frame: T) -> Option<T> {
        if self.busy {
            if self.waiting.replace(frame).is_some() {
                self.dropped += 1;
            }
            None
        } else {
            self.busy = true;
            Some(frame)
        }
    }

    /// Called when the painted frame is decoded. Returns the waiting frame to paint next, if any.
    pub fn finish(&mut self) -> Option<T> {
        match self.waiting.take() {
            Some(next) => Some(next),
            None => {
                self.busy = false;
                None
            }
        }
    }

    /// Frames replaced before they were painted.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// The `data:` URL of a base64 JPEG frame.
#[must_use]
pub fn jpeg_data_url(jpeg_base64: &str) -> String {
    format!("data:image/jpeg;base64,{jpeg_base64}")
}

/// The image of the active tab, with the cursor overlay on top. Empty until the first frame arrives.
#[component]
pub fn Viewer(ctx: Ctx) -> impl IntoView {
    let frame = move || {
        ctx.state.with(|s| {
            let tab = s.browser.active.clone()?;
            s.browser.frames.get(&tab).cloned()
        })
    };
    view! {
        <div class="browser-viewer" role="region" aria-label="Browser page">
            {move || {
                frame().map(|f| {
                    let src = jpeg_data_url(&f.jpeg_base64);
                    let natural = (f.width, f.height);
                    let cursor = f.cursor;
                    view! {
                        <div class="browser-stage">
                            <img class="browser-frame" src=src alt="Page of the browser tab" width=f.width height=f.height />
                            <super::overlay::CursorOverlay natural=natural cursor=cursor />
                        </div>
                    }
                })
            }}
        </div>
    }
}

/// Whether the state has a frame to show for the active tab.
#[must_use]
pub fn has_frame(state: &BrowserState) -> bool {
    state.active.as_ref().is_some_and(|tab| state.frames.contains_key(tab))
}
