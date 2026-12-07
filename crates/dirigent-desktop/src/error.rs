//! Errors of the desktop service. Every message is a fixed sentence: no path, no command line, no X server text.

/// Why a desktop operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DesktopError {
    /// The process is not inside the sandbox image (`DIRIGENT_SANDBOX=1` and `/.dockerenv`).
    #[error("computer use only runs inside the sandbox image")]
    NotSandboxed,
    /// `desktop.enabled` is off in the settings.
    #[error("computer use is switched off in the settings")]
    Disabled,
    /// A desktop already runs.
    #[error("a desktop is already running")]
    AlreadyRunning,
    /// The screen size is outside the accepted range.
    #[error("the screen size is outside the allowed range")]
    BadSize,
    /// Every display number in the search range is taken.
    #[error("no free display number")]
    NoDisplay,
    /// The directory of the display sockets is not owned by this user or cannot be made private.
    #[error("the display socket directory is not safe to use")]
    SocketDir,
    /// The virtual display did not start.
    #[error("the virtual display could not be started")]
    Spawn,
    /// A frame could not be read from the display.
    #[error("the screen could not be captured")]
    Capture,
    /// A frame could not be encoded.
    #[error("the frame could not be encoded")]
    Encode,
}

impl DesktopError {
    /// The stable code of the error as the HTTP routes report it.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::NotSandboxed => "not_sandboxed",
            Self::Disabled => "disabled",
            Self::AlreadyRunning => "already_running",
            Self::BadSize => "bad_size",
            Self::NoDisplay => "no_display",
            Self::SocketDir => "socket_dir",
            Self::Spawn => "spawn_failed",
            Self::Capture => "capture_failed",
            Self::Encode => "encode_failed",
        }
    }
}
