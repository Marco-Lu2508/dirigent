//! The Groq transcription provider: the OpenAI-compatible multipart endpoint under `/openai/v1`.

use async_trait::async_trait;
use dirigent_types::{TranscriptResult, VoiceProvider};

use crate::error::VoiceError;
use crate::remote::{self, ApiKey, AuthScheme, RemoteConfig};
use crate::transcriber::{AudioInput, Opts, Transcriber};

/// Production origin of the Groq API.
pub const GROQ_BASE: &str = "https://api.groq.com";
/// Path of the transcription endpoint.
pub const GROQ_PATH: &str = "/openai/v1/audio/transcriptions";
/// Model sent with each request.
pub const GROQ_MODEL: &str = "whisper-large-v3-turbo";

/// Groq transcription. `Debug` shows the key as a redaction marker only.
#[derive(Debug, Clone)]
pub struct Groq {
    cfg: RemoteConfig,
}

impl Groq {
    /// Uses `cfg`; tests pass a local base URL here.
    #[must_use]
    pub const fn new(cfg: RemoteConfig) -> Self {
        Self { cfg }
    }

    /// The production endpoint with `key`.
    #[must_use]
    pub fn production(key: ApiKey) -> Self {
        Self::new(RemoteConfig::new(GROQ_BASE, key, AuthScheme::Bearer))
    }
}

#[async_trait]
impl Transcriber for Groq {
    async fn transcribe(&self, audio: &AudioInput, opts: &Opts) -> Result<TranscriptResult, VoiceError> {
        remote::transcribe_multipart(&self.cfg, VoiceProvider::Groq, GROQ_PATH, GROQ_MODEL, audio, opts).await
    }
}
