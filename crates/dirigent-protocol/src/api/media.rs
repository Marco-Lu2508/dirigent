//! Request and response bodies of the desktop and voice routes (`routes/media.rs`). Every body derives `Debug, Clone,
//! PartialEq, Eq, Serialize, Deserialize`. The server enforces the limits named in the field docs.

use dirigent_types::VoiceProvider;
use serde::{Deserialize, Serialize};

/// Response of [`crate::routes::DESKTOP_STATUS`] and [`crate::routes::DESKTOP_START`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopStatus {
    /// Computer use is switched on in the settings (`desktop.enabled`).
    pub enabled: bool,
    /// Both sandbox conditions of P5 decision D2 hold: `DIRIGENT_SANDBOX=1` and `/.dockerenv` exists.
    pub sandboxed: bool,
    /// A desktop is running.
    pub running: bool,
    /// Width in pixels; `0` when no desktop runs.
    pub width: u32,
    /// Height in pixels; `0` when no desktop runs.
    pub height: u32,
}

/// Body of [`crate::routes::DESKTOP_START`]: the size of the virtual screen. The server refuses sizes outside its
/// own limits with a `400` error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopStartRequest {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Body of [`crate::routes::DESKTOP_INPUT`]: one input event for the virtual screen. The server sends it through
/// XTEST; more than 50 events per second are refused with `429`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesktopInput {
    /// A key press (`down: true`) or release, by X keysym name.
    Key {
        /// The keysym name, for example `Return` or `a`.
        key: String,
        /// `true` for a press, `false` for a release.
        down: bool,
    },
    /// Moves the pointer to a position in pixels.
    Move {
        /// Horizontal position.
        x: u32,
        /// Vertical position.
        y: u32,
    },
    /// A pointer button press or release; 1 is the left button, 2 the middle, 3 the right.
    Button {
        /// The X button number.
        button: u8,
        /// `true` for a press, `false` for a release.
        down: bool,
    },
    /// A scroll step; positive `dy` scrolls down.
    Scroll {
        /// Horizontal steps.
        dx: i32,
        /// Vertical steps.
        dy: i32,
    },
}

/// Body of [`crate::routes::VOICE_LOCAL_MODEL`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelRequest {
    /// `true` starts the download of the configured model (needs the user's click in the UI); `false` only reports.
    pub download: bool,
}

/// Response of [`crate::routes::VOICE_STATUS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceStatus {
    /// One entry per provider, in the order of [`VoiceProvider`].
    pub providers: Vec<VoiceProviderStatus>,
}

/// Availability of one dictation provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceProviderStatus {
    /// The provider.
    pub id: VoiceProvider,
    /// The provider can be used now.
    pub available: bool,
    /// Why it cannot, as a stable code such as `no_key`, `model_missing`, `realtime_unavailable` or
    /// `not_compiled`; `None` when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Response of [`crate::routes::VOICE_LOCAL_MODEL`] on `GET`: whether the configured local model file is on disk.
/// The server never sends the path of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelStatus {
    /// The model file is present.
    pub present: bool,
    /// Size of the model file in bytes; absent when the file is not present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}
