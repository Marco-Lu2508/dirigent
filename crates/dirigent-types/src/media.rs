//! Computer use, dictation and realtime voice: the wire types of the P5 media services (`docs/plans/P5-media.md`,
//! section 5). The desktop service (`dirigent-desktop`) and the voice service (`dirigent-voice`) produce and consume
//! these values; the server owns the routes and the sandbox gate. Nothing here holds a secret.

use serde::{Deserialize, Serialize};

use crate::settings::SettingsError;

/// Smallest accepted `desktop.fps`.
pub const DESKTOP_FPS_MIN: u8 = 1;
/// Largest accepted `desktop.fps`.
pub const DESKTOP_FPS_MAX: u8 = 15;
/// Smallest accepted `desktop.quality`.
pub const DESKTOP_QUALITY_MIN: u8 = 30;
/// Largest accepted `desktop.quality`.
pub const DESKTOP_QUALITY_MAX: u8 = 90;
/// Longest accepted `voice.language` tag, in characters.
pub const LANGUAGE_MAX_CHARS: usize = 16;
/// Longest accepted `voice.local_model` name, in bytes.
pub const LOCAL_MODEL_MAX_CHARS: usize = 64;
/// Most entries of `voice.realtime.models` and `voice.realtime.voices`.
pub const REALTIME_LIST_MAX: usize = 16;
/// Longest entry of the realtime allow-lists, in bytes.
pub const REALTIME_NAME_MAX_CHARS: usize = 64;
/// Accepted range of `voice.realtime.idle_timeout_secs`.
pub const REALTIME_IDLE_RANGE: std::ops::RangeInclusive<u32> = 10..=3600;
/// Accepted range of `voice.realtime.max_session_secs`.
pub const REALTIME_MAX_RANGE: std::ops::RangeInclusive<u32> = 30..=7200;

/// An event of the desktop service. JSON: `{"type": "frame", "data": {...}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum DesktopEvent {
    /// A captured frame of the desktop.
    Frame {
        /// Counts the frames of one desktop, from 1.
        seq: u64,
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// Base64 (standard alphabet) of the JPEG bytes.
        jpeg_b64: String,
    },
    /// The desktop stopped; the reason is safe to show.
    Stopped {
        /// Why the desktop stopped.
        reason: String,
    },
}

/// Settings of computer use. Off by default; the sandbox gate of the server still applies (P5 decision D2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DesktopSettings {
    /// Computer use may be started. Default `false`.
    pub enabled: bool,
    /// Frames per second, `DESKTOP_FPS_MIN..=DESKTOP_FPS_MAX`. Default 5.
    pub fps: u8,
    /// JPEG quality, `DESKTOP_QUALITY_MIN..=DESKTOP_QUALITY_MAX`. Default 60.
    pub quality: u8,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self { enabled: false, fps: 5, quality: 60 }
    }
}

/// A dictation or realtime provider. `Local` runs a model in the server process and needs no key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceProvider {
    /// The in-process whisper model.
    #[default]
    Local,
    /// The `OpenAI` transcription API.
    OpenAi,
    /// The Groq transcription API.
    Groq,
    /// The Deepgram transcription API.
    Deepgram,
}

/// Settings of dictation and the voice companion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceSettings {
    /// Provider used for dictation. Default `local`.
    pub provider: VoiceProvider,
    /// Name of the local model; a catalogue name, never a path. Default `base.en`.
    pub local_model: String,
    /// BCP-47 tag of the spoken language, at most 16 characters; `None` detects it. Default `None`.
    pub language: Option<String>,
    /// The realtime companion relay (P5 PFM5).
    pub realtime: RealtimeSettings,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            provider: VoiceProvider::Local,
            local_model: "base.en".to_owned(),
            language: None,
            realtime: RealtimeSettings::default(),
        }
    }
}

/// Limits and choices of the realtime companion relay. Both allow-lists are empty by default: no model or voice name
/// is preset, so a session can only start with a choice the operator wrote down.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RealtimeSettings {
    /// Model names a `start` frame may choose. Default: none.
    pub models: Vec<String>,
    /// Voice names a `start` frame may choose. Default: none.
    pub voices: Vec<String>,
    /// A session ends after this many seconds without a frame from the browser. Default 600.
    pub idle_timeout_secs: u32,
    /// A session ends after this many seconds in any case. Default 1800.
    pub max_session_secs: u32,
}

impl Default for RealtimeSettings {
    fn default() -> Self {
        Self { models: Vec::new(), voices: Vec::new(), idle_timeout_secs: 600, max_session_secs: 1800 }
    }
}

/// True for a plain allow-list entry: letters, digits, `.`, `-`, `_` or `:`, at most 64 bytes.
fn realtime_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= REALTIME_NAME_MAX_CHARS
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

/// Checks the realtime settings: plain allow-list entries (at most 16 per list) and timeouts inside their ranges.
fn validate_realtime(realtime: &RealtimeSettings) -> Result<(), SettingsError> {
    for (key, list) in [("models", &realtime.models), ("voices", &realtime.voices)] {
        if list.len() > REALTIME_LIST_MAX || !list.iter().all(|name| realtime_name_ok(name)) {
            return Err(SettingsError(format!(
                "voice.realtime.{key}: at most {REALTIME_LIST_MAX} plain names of letters, digits, '.', '-', '_' or ':'"
            )));
        }
    }
    if !REALTIME_IDLE_RANGE.contains(&realtime.idle_timeout_secs) {
        return Err(SettingsError("voice.realtime.idle_timeout_secs: 10 to 3600".to_owned()));
    }
    if !REALTIME_MAX_RANGE.contains(&realtime.max_session_secs) {
        return Err(SettingsError("voice.realtime.max_session_secs: 30 to 7200".to_owned()));
    }
    Ok(())
}

/// The text of one dictation request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptResult {
    /// The recognised text.
    pub text: String,
    /// The language the provider detected or was given, if known.
    pub language: Option<String>,
    /// The provider that produced the text.
    pub provider: VoiceProvider,
}

/// A frame the browser sends on the realtime companion socket. JSON: `{"type": "audio", ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RealtimeClientFrame {
    /// The first frame of a session: the model and voice the user chose. Both must be in the allow-lists of
    /// `voice.realtime` (P5 PFM5).
    Start {
        /// The realtime model.
        model: String,
        /// The voice of the assistant.
        voice: String,
    },
    /// Microphone audio, 16-bit PCM, base64 encoded.
    Audio {
        /// Base64 (standard alphabet) of the PCM samples.
        pcm16_b64: String,
    },
    /// The user's answer to a `ToolCall` that needs confirmation.
    Confirm {
        /// The call being answered.
        call_id: String,
        /// `true` runs the call, `false` refuses it.
        ok: bool,
    },
    /// The user ended the companion session.
    Stop,
}

/// A frame the server sends on the realtime companion socket. JSON: `{"type": "transcript", ...}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RealtimeServerFrame {
    /// The provider connection is open; audio may flow (P5 PFM5).
    Ready,
    /// The server ends the session; the reason is a stable code such as `idle_timeout`, `max_duration`, `stopped`
    /// or `provider_closed` (P5 PFM5).
    Closed {
        /// Why the session ended.
        reason: String,
    },
    /// A transcript line of the user or the assistant.
    Transcript {
        /// `user` or `assistant`.
        role: String,
        /// The spoken text.
        text: String,
    },
    /// The model asks for one of the closed set of companion tools.
    ToolCall {
        /// Identifies the call in the later `Confirm` frame.
        call_id: String,
        /// The tool name, one of the three companion tools.
        name: String,
        /// The arguments the model gave.
        args: serde_json::Value,
    },
    /// Assistant speech, 16-bit PCM, base64 encoded.
    Audio {
        /// Base64 (standard alphabet) of the PCM samples.
        pcm16_b64: String,
    },
    /// The session failed; the code is stable and safe to show.
    Error {
        /// A stable error code such as `realtime_unavailable`.
        code: String,
    },
}

/// An event of the voice service. Only the local model download reports progress for now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum VoiceEvent {
    /// The local model download advanced.
    LocalModelProgress {
        /// Percent done, 0 to 100.
        percent: u8,
    },
}

/// Checks the voice settings: `language` is a tag of letters, digits and `-` at most 16 characters long, and
/// `local_model` is a plain name (no `/`, `\` or `..`), at most 64 bytes.
pub(crate) fn validate_voice(voice: &VoiceSettings) -> Result<(), SettingsError> {
    if let Some(language) = &voice.language {
        let tag_ok = !language.is_empty()
            && language.chars().count() <= LANGUAGE_MAX_CHARS
            && language.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !tag_ok {
            return Err(SettingsError(format!(
                "voice.language: a BCP-47 tag of at most {LANGUAGE_MAX_CHARS} characters"
            )));
        }
    }
    let model = &voice.local_model;
    let model_ok = !model.is_empty()
        && model.len() <= LOCAL_MODEL_MAX_CHARS
        && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !model.contains("..");
    if !model_ok {
        return Err(SettingsError(
            "voice.local_model: a model name of letters, digits, '.', '-' or '_' (no path)".to_owned(),
        ));
    }
    validate_realtime(&voice.realtime)
}
