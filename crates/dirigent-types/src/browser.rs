//! Browser service wire types (P4): tabs, actions, frames, page shares, annotations and the browser settings. The
//! Chromium process and the `DevTools` connection live in `dirigent-browser`; this crate only describes the data.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ids::SessionId;
use crate::settings::SettingsError;

/// Identifier of a browser tab. The server generates it; on the wire it is an opaque string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TabId(pub String);

impl TabId {
    /// Wraps any string-like value.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Browser settings: Chromium, tab and frame limits, the host allow-list and the download limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BrowserSettings {
    /// Chromium binary; `None` looks for one on the search path.
    pub chromium: Option<PathBuf>,
    /// Open tabs per agent session, 1 to 16. Default 4.
    pub max_tabs_per_session: u32,
    /// Screencast frames per second, 1 to 15. Default 10.
    pub frame_fps: u32,
    /// Hosts the agent may open: an exact host or `*.suffix`, at most 200 entries. Default none.
    pub allow_hosts: Vec<String>,
    /// Largest download, in bytes. Default 52,428,800 (50 MiB).
    pub download_limit_bytes: u64,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            chromium: None,
            max_tabs_per_session: 4,
            frame_fps: 10,
            allow_hosts: Vec::new(),
            download_limit_bytes: 52_428_800,
        }
    }
}

impl BrowserSettings {
    /// Checks the ranges of the browser settings and the form of every allow-list entry.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError`] naming the key that is out of range or malformed.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let tabs = self.max_tabs_per_session;
        if !(1..=16).contains(&tabs) {
            return Err(SettingsError(format!("browser.max_tabs_per_session: {tabs} is outside 1..=16")));
        }
        let fps = self.frame_fps;
        if !(1..=15).contains(&fps) {
            return Err(SettingsError(format!("browser.frame_fps: {fps} is outside 1..=15")));
        }
        if self.allow_hosts.len() > 200 {
            return Err(SettingsError(format!(
                "browser.allow_hosts: at most 200 entries, got {}",
                self.allow_hosts.len()
            )));
        }
        for host in &self.allow_hosts {
            if !is_host_pattern(host) {
                return Err(SettingsError(format!(
                    "browser.allow_hosts: '{host}' is not a host or *.suffix"
                )));
            }
        }
        Ok(())
    }
}

/// An exact host or a `*.suffix` pattern: dot-separated labels of letters, digits and hyphens.
fn is_host_pattern(entry: &str) -> bool {
    let host = entry.strip_prefix("*.").unwrap_or(entry);
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// One action in a tab. The tag is `kind`; `Click` coordinates are viewport pixels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserAction {
    /// Click at viewport coordinates.
    Click {
        /// Horizontal position in CSS pixels.
        x: f64,
        /// Vertical position in CSS pixels.
        y: f64,
    },
    /// Type text into the focused element; at most 4,000 characters.
    Type {
        /// The text.
        text: String,
    },
    /// Press one key, for example `Enter`.
    Key {
        /// Key name.
        key: String,
    },
    /// Scroll vertically by `dy` pixels; negative scrolls up.
    Scroll {
        /// Pixels to scroll.
        dy: i32,
    },
    /// Load a URL in the tab.
    Navigate {
        /// Absolute URL.
        url: String,
    },
    /// Wait for `ms` milliseconds; at most 10,000.
    Wait {
        /// Milliseconds.
        ms: u32,
    },
}

/// Result of a [`BrowserAction`]: whether it succeeded and where the tab is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionResult {
    /// Whether the action succeeded.
    pub ok: bool,
    /// URL of the tab after the action.
    pub url: String,
    /// Title of the page after the action.
    pub title: String,
}

/// One screencast frame: a JPEG of the tab and the pointer position when the browser reports one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowserFrame {
    /// The tab the frame shows.
    pub tab: TabId,
    /// Frame counter of the tab, increasing.
    pub seq: u64,
    /// Width of the frame in pixels.
    pub width: u32,
    /// Height of the frame in pixels.
    pub height: u32,
    /// The JPEG bytes, base64 encoded.
    pub jpeg_base64: String,
    /// Pointer position in CSS pixels, when known.
    pub cursor: Option<(f64, f64)>,
}

// `cursor` holds `f64` values, so the derive cannot provide `Eq`; `GlobalEvent` needs it. Coordinates come from the
// browser and are never NaN in a valid frame, so equality is reflexive for values the server sends.
impl Eq for BrowserFrame {}

/// Browser events. The tag is `type`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BrowserEvent {
    /// A tab was opened for a session.
    TabOpened {
        /// The new tab.
        tab: TabId,
        /// The session that owns it.
        session: SessionId,
    },
    /// A tab was closed.
    TabClosed {
        /// The closed tab.
        tab: TabId,
    },
    /// A screencast frame.
    Frame(BrowserFrame),
    /// The user took over a session's browser (`on: true`) or handed it back.
    Takeover {
        /// The session.
        session: SessionId,
        /// Whether the takeover is on.
        on: bool,
    },
    /// A navigation or request was refused; `reason` is a short code, never a page's text.
    Blocked {
        /// The tab.
        tab: TabId,
        /// The refused URL.
        url: String,
        /// Short reason code.
        reason: String,
    },
}

/// A box in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// A note the user drew over a page; it travels with the next prompt of the session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    /// Identifier, unique within the session.
    pub id: u64,
    /// The tab annotated.
    pub tab: TabId,
    /// CSS selector of the element under the box; at most 512 characters.
    pub selector: String,
    /// Text of the element; at most 500 characters.
    pub text: String,
    /// The user's note; at most 2,000 characters.
    pub note: String,
    /// The box drawn.
    pub rect: Rect,
}

/// A console error of a page. Messages are shown and shared as text only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsoleError {
    /// Level as the page reported it, for example `error`.
    pub level: String,
    /// The message text.
    pub message: String,
}

/// A page shared with the agent: URL, title, console errors and an optional snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageShare {
    /// The tab shared.
    pub tab: TabId,
    /// URL of the page.
    pub url: String,
    /// Title of the page.
    pub title: String,
    /// Console errors, at most 200.
    pub errors: Vec<ConsoleError>,
    /// PNG snapshot, base64 encoded; at most 2 MiB decoded.
    pub snapshot_base64: Option<String>,
}
