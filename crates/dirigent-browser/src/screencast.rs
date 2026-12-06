//! Screencast of one tab (P4 PB7): the `Page.screencastFrame` events of the tab, turned into [`BrowserFrame`]s and fanned
//! out to every subscriber of the tab.
//!
//! One pump task per tab does the conversion. It queues each frame on the tab's `broadcast` channel and acks the frame
//! right after it is queued. A subscriber that falls behind skips its oldest frames; it never holds up the pump, the CDP
//! reader or another subscriber. Dropping the [`Screencast`] stops the pump and closes every subscription, so the frames
//! end with the session that owns the tab.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dirigent_types::{BrowserFrame, TabId};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

use crate::cdp::{SessionEvents, SessionHandle};
use crate::error::BrowserError;

/// JPEG quality of every screencast frame (decision D4).
pub const JPEG_QUALITY: u32 = 60;
/// Frames a subscriber may hold before its oldest frames are skipped.
pub const FRAME_BUFFER: usize = 4;
/// Rate the browser composites frames at, before `everyNthFrame` thins them out.
const SOURCE_FPS: u32 = 60;

/// Last pointer position of the tab, in CSS pixels, shared between the service and the pump.
type Cursor = Arc<Mutex<Option<(f64, f64)>>>;

/// The `everyNthFrame` value that gives about `frame_fps` frames per second. `frame_fps` is clamped to `1..=60`.
#[must_use]
pub fn every_nth_frame(frame_fps: u32) -> u32 {
    SOURCE_FPS / frame_fps.clamp(1, SOURCE_FPS)
}

/// A running screencast of one tab. Subscribers get frames until this value is dropped.
pub struct Screencast {
    frames: broadcast::Sender<BrowserFrame>,
    cursor: Cursor,
    pump: JoinHandle<()>,
}

impl Screencast {
    /// Starts `Page.startScreencast` on the attached tab and spawns its pump.
    ///
    /// The pump subscribes to the tab's events before the start request, so no frame of the start is lost.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Cdp`] or [`BrowserError::Timeout`] when the browser refuses the start.
    pub async fn start(cdp: SessionHandle, tab: TabId, frame_fps: u32) -> Result<Self, BrowserError> {
        let events = cdp.subscribe();
        let start = json!({
            "format": "jpeg",
            "quality": JPEG_QUALITY,
            "everyNthFrame": every_nth_frame(frame_fps),
        });
        cdp.send("Page.startScreencast", start).await?;
        let (frames, _) = broadcast::channel(FRAME_BUFFER);
        let cursor: Cursor = Arc::new(Mutex::new(None));
        let pump = tokio::spawn(pump(events, cdp, tab, frames.clone(), Arc::clone(&cursor)));
        Ok(Self { frames, cursor, pump })
    }

    /// A receiver of the frames from now on. A receiver that falls more than [`FRAME_BUFFER`] frames behind skips
    /// the oldest ones.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<BrowserFrame> {
        self.frames.subscribe()
    }

    /// Sets the pointer position that the next frames carry.
    pub fn set_cursor(&self, x: f64, y: f64) {
        *lock(&self.cursor) = Some((x, y));
    }

    /// Clears the pointer position: the frames that follow carry no cursor until the next click or input.
    pub fn clear_cursor(&self) {
        *lock(&self.cursor) = None;
    }
}

impl Drop for Screencast {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

/// Turns each screencast frame into a [`BrowserFrame`] and acks it once queued. Ends when the connection closes.
async fn pump(
    mut events: SessionEvents,
    cdp: SessionHandle,
    tab: TabId,
    frames: broadcast::Sender<BrowserFrame>,
    cursor: Cursor,
) {
    let mut seq = 0_u64;
    while let Some(event) = events.recv().await {
        if event.method != "Page.screencastFrame" {
            continue;
        }
        // The ack id is the frame's own `sessionId`; without it the frame cannot be acked, so it is skipped.
        let Some(ack) = event.params.get("sessionId").and_then(Value::as_u64) else {
            continue;
        };
        let pointer = *lock(&cursor);
        if let Some(frame) = decode(&tab, seq + 1, &event.params, pointer) {
            seq += 1;
            // A send error only means no subscriber is listening; the frame is dropped on purpose.
            let _ = frames.send(frame);
        }
        // The ack follows the queueing, so the browser's next frame never overtakes the one just queued.
        let _ = cdp.send("Page.screencastFrameAck", json!({ "sessionId": ack })).await;
    }
}

/// Builds the frame from the event parameters. `None` when the browser sent no image.
fn decode(tab: &TabId, seq: u64, params: &Value, cursor: Option<(f64, f64)>) -> Option<BrowserFrame> {
    let jpeg_base64 = params.get("data")?.as_str()?.to_owned();
    let metadata = params.get("metadata");
    Some(BrowserFrame {
        tab: tab.clone(),
        seq,
        width: dimension(metadata, "deviceWidth"),
        height: dimension(metadata, "deviceHeight"),
        jpeg_base64,
        cursor,
    })
}

/// A pixel size from the frame metadata; 0 when the browser omits it or it does not fit.
fn dimension(metadata: Option<&Value>, key: &str) -> u32 {
    metadata.and_then(|m| m.get(key)).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
