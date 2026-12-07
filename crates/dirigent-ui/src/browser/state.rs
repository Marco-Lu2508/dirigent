//! The browser pane's state: the frames of each tab, the tab list, the active tab, the takeover mirror and the notice. The
//! reducer `apply_event` folds `BrowserEvent`s from the event stream into it; it is pure and tested natively.

use std::collections::HashMap;

use dirigent_types::{BrowserEvent, BrowserFrame, TabId};

use super::toolbar::Takeover;
use super::viewer::{FrameDecision, decide, decoded_len};

/// Notice shown when a frame is dropped for its size.
pub const FRAME_TOO_LARGE: &str = "A page frame was too large to show and was dropped.";

/// The browser state of the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserState {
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
}

impl BrowserState {
    /// Whether the user has taken over the browser, as the server confirmed it.
    #[must_use]
    pub fn takeover_on(&self) -> bool {
        self.takeover.on
    }

    /// Folds one browser event into the state.
    pub fn apply_event(&mut self, event: &BrowserEvent) {
        match event {
            BrowserEvent::TabOpened { tab, .. } => {
                if !self.tabs.contains(tab) {
                    self.tabs.push(tab.clone());
                }
                if self.active.is_none() {
                    self.active = Some(tab.clone());
                }
            }
            BrowserEvent::TabClosed { tab } => {
                self.tabs.retain(|t| t != tab);
                self.frames.remove(tab);
                if self.active.as_ref() == Some(tab) {
                    self.active = self.tabs.first().cloned();
                }
            }
            BrowserEvent::Frame(frame) => {
                self.apply_frame(frame.clone());
            }
            BrowserEvent::Takeover { on, .. } => self.takeover.confirm(*on),
            BrowserEvent::Blocked { .. } => {}
        }
    }

    /// Stores a frame, unless its size policy drops it. Returns what was decided. A frame that is too large is dropped
    /// and the notice is set; a frame too short to be a JPEG is ignored silently.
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
}
