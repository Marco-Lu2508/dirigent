//! Pure logic of the browser pane (P4 PB11): the frame size policy, frame pacing, cursor mapping, the takeover mirror,
//! the input throttle and the share status text. No DOM and no leptos here, so `tests/browser_ui.rs` includes this file
//! and runs the tests natively.

/// Largest frame the UI keeps, in decoded bytes. A larger frame is dropped and a notice is shown.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// Smallest plausible JPEG: the start and end markers. Shorter payloads are ignored silently.
pub const MIN_FRAME_BYTES: usize = 4;

/// `browser.input` messages per second while taken over (PB11: at most 30).
pub const INPUT_PER_SECOND: f64 = 30.0;

/// What the pane does with an incoming frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDecision {
    /// The frame is stored and shown.
    Paint,
    /// The frame is too short to be a JPEG; ignored without a notice.
    Ignore,
    /// The frame is above [`MAX_FRAME_BYTES`]; dropped and the notice is set.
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

/// The inverse of [`scale_cursor`]: a point in displayed CSS pixels to natural frame pixels, clamped to the frame.
/// `None` for a zero natural size, a non-positive or non-finite displayed size, or a non-finite point.
#[must_use]
pub fn to_natural(point: (f64, f64), displayed: (f64, f64), natural: (u32, u32)) -> Option<(f64, f64)> {
    let (x, y) = point;
    let (dw, dh) = displayed;
    if natural.0 == 0 || natural.1 == 0 || !x.is_finite() || !y.is_finite() {
        return None;
    }
    if !dw.is_finite() || !dh.is_finite() || dw <= 0.0 || dh <= 0.0 {
        return None;
    }
    let (nw, nh) = (f64::from(natural.0), f64::from(natural.1));
    Some(((x * nw / dw).clamp(0.0, nw), (y * nh / dh).clamp(0.0, nh)))
}

/// Position of the agent's pointer marker in displayed CSS pixels, or `None` when nothing is drawn.
#[must_use]
pub fn marker_position(
    cursor: Option<(f64, f64)>,
    natural: (u32, u32),
    displayed: (f64, f64),
) -> Option<(f64, f64)> {
    scale_cursor(cursor?, natural, displayed)
}

/// Frame pacing with a drop policy: one frame is painted at a time; a frame that arrives while the previous one is still
/// being decoded replaces the waiting one. Nothing queues, so a slow screen costs frames, not memory. The view calls
/// [`Pacer::finish`] on the image's load or error event, so a stuck decode cannot block the pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pacer<T> {
    busy: bool,
    waiting: Option<T>,
}

impl<T> Default for Pacer<T> {
    fn default() -> Self {
        Self { busy: false, waiting: None }
    }
}

impl<T> Pacer<T> {
    /// Offers a frame. Returns it when it may be painted now; otherwise it waits and replaces any earlier waiting frame.
    pub fn offer(&mut self, frame: T) -> Option<T> {
        if self.busy {
            self.waiting = Some(frame);
            None
        } else {
            self.busy = true;
            Some(frame)
        }
    }

    /// Called when the painted frame is decoded or failed. Returns the waiting frame to paint next, if any.
    pub fn finish(&mut self) -> Option<T> {
        let next = self.waiting.take();
        if next.is_none() {
            self.busy = false;
        }
        next
    }
}

/// The takeover mirror of the UI. It holds the last state the server confirmed and whether a request is in flight. A
/// click while a request is in flight is ignored, so one click sends exactly one request.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Takeover {
    /// The state the server confirmed.
    pub on: bool,
    /// A `takeover` request is waiting for its answer.
    pub inflight: bool,
}

impl Takeover {
    /// A click on the button: the value to send, or `None` while a request is in flight.
    pub fn click(&mut self) -> Option<bool> {
        if self.inflight {
            return None;
        }
        self.inflight = true;
        Some(!self.on)
    }

    /// The server confirmed `on`, as the answer to a request or as an event.
    pub fn confirm(&mut self, on: bool) {
        self.on = on;
        self.inflight = false;
    }

    /// The request failed: the state stays as it was and the next click may send again.
    pub fn fail(&mut self) {
        self.inflight = false;
    }
}

/// Rate limit of `browser.input` messages: a minimum interval between two sends.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Throttle {
    last_ms: Option<f64>,
}

impl Throttle {
    /// Whether an event at `now_ms` may be sent. A NaN or infinite time is refused.
    pub fn allow(&mut self, now_ms: f64) -> bool {
        if !now_ms.is_finite() {
            return false;
        }
        let interval = 1000.0 / INPUT_PER_SECOND;
        match self.last_ms {
            Some(last) if now_ms - last < interval => false,
            _ => {
                self.last_ms = Some(now_ms);
                true
            }
        }
    }
}

/// The share button's status line: the error count of the last share, as fixed text.
#[must_use]
pub fn share_status(errors: usize) -> String {
    match errors {
        0 => "Page shared. No console errors.".to_owned(),
        1 => "Page shared. 1 console error.".to_owned(),
        n => format!("Page shared. {n} console errors."),
    }
}

/// The `data:` URL of a base64 JPEG frame.
#[must_use]
pub fn jpeg_data_url(jpeg_base64: &str) -> String {
    format!("data:image/jpeg;base64,{jpeg_base64}")
}
