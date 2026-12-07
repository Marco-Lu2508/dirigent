//! The `OpenAI` transcription provider: `POST /v1/audio/transcriptions`, multipart with `file` and `model`.
//! The tests use `remote::RemoteConfig` with a local base.

use async_trait::async_trait;
use dirigent_types::{TranscriptResult, VoiceProvider};

use crate::error::VoiceError;
use crate::remote::{self, ApiKey, AuthScheme, RemoteConfig};
use crate::transcriber::{AudioInput, Opts, Transcriber};

/// Production origin of the `OpenAI` API.
pub const OPENAI_BASE: &str = "https://api.openai.com";
/// Path of the transcription endpoint.
pub const OPENAI_PATH: &str = "/v1/audio/transcriptions";
/// Model sent with each request.
pub const OPENAI_MODEL: &str = "gpt-4o-mini-transcribe";

/// `OpenAI` transcription. `Debug` shows the key as a redaction marker only.
#[derive(Debug, Clone)]
pub struct OpenAi {
    cfg: RemoteConfig,
}

impl OpenAi {
    /// Uses `cfg`; tests pass a local base URL here.
    #[must_use]
    pub const fn new(cfg: RemoteConfig) -> Self {
        Self { cfg }
    }

    /// The production endpoint with `key`.
    #[must_use]
    pub fn production(key: ApiKey) -> Self {
        Self::new(RemoteConfig::new(OPENAI_BASE, key, AuthScheme::Bearer))
    }
}

#[async_trait]
impl Transcriber for OpenAi {
    async fn transcribe(&self, audio: &AudioInput, opts: &Opts) -> Result<TranscriptResult, VoiceError> {
        remote::transcribe_multipart(&self.cfg, VoiceProvider::OpenAi, OPENAI_PATH, OPENAI_MODEL, audio, opts)
            .await
    }
}
