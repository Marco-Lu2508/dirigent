//! The browser pane's state: frames per tab, the tab list, the active tab, the takeover mirror, the input throttle, the
//! frame pacer, the pending annotations and the notice. `BrowserState::apply_event` folds the events of the stream into
//! it. Pure: no DOM, tested natively in `tests/browser_ui.rs`.

use std::collections::HashMap;

use dirigent_types::{BrowserEvent, BrowserFrame, TabId};

use super::logic::{FrameDecision, Pacer, Takeover, decide, decoded_len};
use super::wire::BrowserWire;

/// Notice shown when a frame is dropped for its size.
pub const FRAME_TOO_LARGE: &str = "A page frame was too large to show and was dropped.";

/// Fallback text when the server reported no browser but named no reason.
pub const UNAVAILABLE: &str = "The browser is not available on this server.";

/// Notice shown when the server refused a navigation of the page.
pub const BLOCKED: &str = "A page address was refused by the host allow-list.";

/// Notice shown when the server refused a subscription or an input of the frame stream.
pub const REFUSED: &str = "The page refused this request.";

/// A pending annotation as the composer shows it: an id, the tab, the element text and the note. Stored without the
/// box, so the state stays `Eq`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnotationChip {
    /// Identifier of the annotation, unique within the session.
    pub id: u64,
    /// The tab annotated.
    pub tab: TabId,
    /// The agent session the annotation is for.
    pub session: String,
    /// The note, as typed.
    pub note: String,
}

/// The browser state of the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserState {
    /// The browser session of this client, from the bootstrap. Empty when the server has no browser service.
    pub own: String,
    /// Why the server has no browser service, from the bootstrap. `Some` forces the unavailable pane even if a
    /// session string arrived: the server's word wins over stale fields.
    pub unavailable_reason: Option<String>,
    /// The tabs of the session, in the order the server opened them.
    pub tabs: Vec<TabId>,
    /// The tab shown. One tab at a time.
    pub active: Option<TabId>,
    /// The latest frame of each tab.
    pub frames: HashMap<TabId, BrowserFrame>,
    /// The takeover mirror of the session.
    pub takeover: Takeover,
    /// A notice for the user, as fixed text.
    pub notice: Option<&'static str>,
    /// Paces the frames: one is painted at a time, the newest waits.
    pub pacer: Pacer<BrowserFrame>,
    /// Pending annotations of this client, shown as chips above the composer.
    pub annotations: Vec<AnnotationChip>,
}

impl BrowserState {
    /// Sets the browser session of this client, from the bootstrap.
    pub fn set_own(&mut self, session: &str) {
        self.own.clear();
        self.own.push_str(session);
    }

    /// Whether the server has a browser service for this client. A reported unavailable reason always wins,
    /// so a server without a wired-in browser shows the unavailable pane instead of dead controls.
    #[must_use]
    pub fn available(&self) -> bool {
        self.unavailable_reason.is_none() && !self.own.is_empty()
    }

    /// Sets the server-reported reason for having no browser service (`None` when one is wired in).
    pub fn set_unavailable_reason(&mut self, reason: Option<String>) {
        self.unavailable_reason = reason;
    }

    /// Whether the user has taken over the browser, as the server confirmed it.
    #[must_use]
    pub fn takeover_on(&self) -> bool {
        self.takeover.on
    }

    /// Folds one browser event into the state. Tab and takeover events of another session are ignored.
    pub fn apply_event(&mut self, event: &BrowserEvent) {
        match event {
            BrowserEvent::TabOpened { tab, session } => {
                if session.0 != self.own {
                    return;
                }
                if !self.tabs.contains(tab) {
                    self.tabs.push(tab.clone());
                }
                if self.active.is_none() {
                    self.select(tab.clone());
                }
            }
            BrowserEvent::TabClosed { tab } => {
                self.tabs.retain(|t| t != tab);
                self.frames.remove(tab);
                if self.active.as_ref() == Some(tab) {
                    let next = self.tabs.first().cloned();
                    self.select_opt(next);
                }
            }
            BrowserEvent::Frame(frame) => self.on_frame(frame.clone()),
            BrowserEvent::Takeover { session, on } => {
                if session.0 == self.own {
                    self.takeover.confirm(*on);
                }
            }
            BrowserEvent::Blocked { .. } => self.notice = Some(BLOCKED),
        }
    }

    /// Folds a message of the frame stream (a frame, or a refused subscription or input) into the state.
    pub fn apply_wire(&mut self, wire: BrowserWire) {
        match wire {
            BrowserWire::Frame(frame) => self.on_frame(frame),
            BrowserWire::Error { .. } => self.notice = Some(REFUSED),
        }
    }

    /// Makes `tab` the shown tab and restarts the pacer, so a frame waiting for the old tab cannot hold the pane.
    pub fn select(&mut self, tab: TabId) {
        self.select_opt(Some(tab));
    }

    fn select_opt(&mut self, tab: Option<TabId>) {
        self.active = tab;
        self.pacer = Pacer::default();
    }

    /// A frame from the stream. It is painted now or waits behind the frame being decoded.
    pub fn on_frame(&mut self, frame: BrowserFrame) {
        if let Some(now) = self.pacer.offer(frame) {
            self.paint_or_skip(now);
        }
    }

    /// The image of the shown frame has loaded or failed: the next waiting frame, if any, may be painted.
    pub fn frame_decoded(&mut self) {
        if let Some(next) = self.pacer.finish() {
            self.paint_or_skip(next);
        }
    }

    /// Stores a frame. A frame that renders nothing (another tab, or dropped by size) releases the pacer at once, so no
    /// frame can wait for a load event that never comes.
    fn paint_or_skip(&mut self, mut frame: BrowserFrame) {
        loop {
            let shown = self.active.as_ref() == Some(&frame.tab);
            let decision = self.apply_frame(frame);
            if shown && decision == FrameDecision::Paint {
                return;
            }
            match self.pacer.finish() {
                Some(next) => frame = next,
                None => return,
            }
        }
    }

    /// Stores a frame, unless its size policy drops it. A frame too large is dropped and the notice is set; a frame
    /// too short to be a JPEG is ignored silently.
    pub fn apply_frame(&mut self, frame: BrowserFrame) -> FrameDecision {
        let decision = decide(decoded_len(&frame.jpeg_base64));
        match decision {
            FrameDecision::Paint => {
                self.frames.insert(frame.tab.clone(), frame);
            }
            FrameDecision::TooLarge => self.notice = Some(FRAME_TOO_LARGE),
            FrameDecision::Ignore => {}
        }
        decision
    }

    /// The frame of the shown tab, if one arrived.
    #[must_use]
    pub fn shown_frame(&self) -> Option<&BrowserFrame> {
        self.active.as_ref().and_then(|tab| self.frames.get(tab))
    }
}
