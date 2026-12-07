//! The transcriber trait and the audio it takes. Every provider implements [`Transcriber`]; the trait is object-safe
//! because `async_trait` boxes the futures.

use async_trait::async_trait;
use dirigent_types::TranscriptResult;

use crate::error::VoiceError;

/// The two audio formats dictation accepts. The browser records `audio/webm`; `audio/wav` is for tests and tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioMime {
    /// `WebM` container (Opus audio from the browser's media recorder).
    Webm,
    /// RIFF WAVE, PCM 16-bit or IEEE float 32-bit.
    Wav,
}

impl AudioMime {
    /// Reads a `Content-Type` value. Parameters after `;` are ignored and the match is case-insensitive. Any other
    /// type gives `None`, which the route answers with 415.
    #[must_use]
    pub fn from_content_type(value: &str) -> Option<Self> {
        let essence = value.split(';').next().unwrap_or_default().trim();
        if essence.eq_ignore_ascii_case("audio/webm") {
            Some(Self::Webm)
        } else if essence.eq_ignore_ascii_case("audio/wav") {
            Some(Self::Wav)
        } else {
            None
        }
    }

    /// The canonical `Content-Type` of the format.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Webm => "audio/webm",
            Self::Wav => "audio/wav",
        }
    }
}

/// One recording to transcribe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioInput {
    /// The format of `bytes`.
    pub mime: AudioMime,
    /// The encoded recording.
    pub bytes: Vec<u8>,
}

/// Options of one transcription. `language` is a BCP-47 tag; `None` lets the provider detect it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opts {
    /// The spoken language, if the user set one.
    pub language: Option<String>,
}

/// Turns one recording into text. Implementations never log the audio, the text or any key.
#[async_trait]
pub trait Transcriber: Send + Sync {
    /// Transcribes `audio`.
    ///
    /// # Errors
    /// [`VoiceError::Timeout`], [`VoiceError::Status`] or [`VoiceError::Transport`] for remote providers,
    /// [`VoiceError::ModelMissing`] or [`VoiceError::Unsupported`] for the local one.
    async fn transcribe(&self, audio: &AudioInput, opts: &Opts) -> Result<TranscriptResult, VoiceError>;
}
