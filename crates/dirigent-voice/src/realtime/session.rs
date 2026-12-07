//! Limits of one realtime session and the check of its `start` frame.

use std::time::Duration;

use dirigent_types::RealtimeSettings;

/// Largest audio frame accepted from the browser, in bytes (about two seconds of 16 kHz mono PCM16).
pub const MAX_AUDIO_FRAME_BYTES: usize = 64 * 1024;
/// Capacity of each relay queue, in frames. A full queue drops the newest audio frame; control frames are never dropped
/// (a queue that stays full for a control frame ends the session).
pub const QUEUE_FRAMES: usize = 32;
/// Most tool calls that may wait for the user's confirmation at once.
pub const MAX_PENDING_CALLS: usize = 8;

/// Time limits of a session, from `voice.realtime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// A session ends after this long without a data frame from the browser.
    pub idle: Duration,
    /// A session ends after this long in any case.
    pub max: Duration,
}

impl Limits {
    /// The limits the settings name.
    #[must_use]
    pub fn from_settings(settings: &RealtimeSettings) -> Self {
        Self {
            idle: Duration::from_secs(u64::from(settings.idle_timeout_secs)),
            max: Duration::from_secs(u64::from(settings.max_session_secs)),
        }
    }
}

/// Why the server ended a session on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    /// No data frame from the browser for the idle time.
    IdleTimeout,
    /// The session reached its hard maximum.
    MaxDuration,
}

impl EndReason {
    /// The stable code sent to the browser.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::IdleTimeout => "idle_timeout",
            Self::MaxDuration => "max_duration",
        }
    }
}

/// What the relay loop does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// A limit is reached: end the session.
    Expired(EndReason),
    /// Nothing to do for this long.
    In(Duration),
}

/// Compares the clock with the limits. `now`, `last_activity` and `started` are readings of the same clock. The
/// hard maximum wins when both limits are reached; a limit is reached exactly at its deadline, not before.
#[must_use]
pub fn next_wake(now: Duration, last_activity: Duration, started: Duration, limits: Limits) -> Wake {
    let max_at = started + limits.max;
    let idle_at = last_activity + limits.idle;
    if now >= max_at {
        Wake::Expired(EndReason::MaxDuration)
    } else if now >= idle_at {
        Wake::Expired(EndReason::IdleTimeout)
    } else {
        Wake::In(max_at.min(idle_at).saturating_sub(now))
    }
}

/// The model and voice a session runs with, both checked against the allow-lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionParams {
    /// The realtime model.
    pub model: String,
    /// The voice of the assistant.
    pub voice: String,
}

/// Why a `start` frame was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartError {
    /// The model is not in `voice.realtime.models` (an empty list allows nothing).
    ModelNotAllowed,
    /// The voice is not in `voice.realtime.voices` (an empty list allows nothing).
    VoiceNotAllowed,
}

impl StartError {
    /// The stable code sent to the browser.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ModelNotAllowed => "model_not_allowed",
            Self::VoiceNotAllowed => "voice_not_allowed",
        }
    }
}

/// Checks the choice of a `start` frame against the allow-lists of the settings.
///
/// # Errors
/// [`StartError`] naming the first choice that is not allowed.
pub fn check_start(
    settings: &RealtimeSettings,
    model: &str,
    voice: &str,
) -> Result<SessionParams, StartError> {
    if !settings.models.iter().any(|allowed| allowed == model) {
        return Err(StartError::ModelNotAllowed);
    }
    if !settings.voices.iter().any(|allowed| allowed == voice) {
        return Err(StartError::VoiceNotAllowed);
    }
    Ok(SessionParams { model: model.to_owned(), voice: voice.to_owned() })
}
