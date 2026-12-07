//! The Deepgram provider: `POST /v1/listen?model=nova-3` with the recording as the raw request body.

use async_trait::async_trait;
use dirigent_types::{TranscriptResult, VoiceProvider};
use serde_json::Value;

use crate::error::VoiceError;
use crate::remote::{self, ApiKey, AuthScheme, RemoteConfig, Request};
use crate::transcriber::{AudioInput, Opts, Transcriber};

/// Production origin of the Deepgram API.
pub const DEEPGRAM_BASE: &str = "https://api.deepgram.com";
/// Model named in the query string.
pub const DEEPGRAM_MODEL: &str = "nova-3";

/// Deepgram transcription. `Debug` shows the key as a redaction marker only.
#[derive(Debug, Clone)]
pub struct Deepgram {
    cfg: RemoteConfig,
}

impl Deepgram {
    /// Uses `cfg`; tests pass a local base URL here.
    #[must_use]
    pub const fn new(cfg: RemoteConfig) -> Self {
        Self { cfg }
    }

    /// The production endpoint with `key`.
    #[must_use]
    pub fn production(key: ApiKey) -> Self {
        Self::new(RemoteConfig::new(DEEPGRAM_BASE, key, AuthScheme::Token))
    }
}

/// Builds the path and query. A language tag is added only when it is letters, digits and `-`, so the query needs no
/// escaping.
fn listen_path(language: Option<&str>) -> String {
    match language {
        Some(tag) if !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => {
            format!("/v1/listen?model={DEEPGRAM_MODEL}&language={tag}")
        }
        _ => format!("/v1/listen?model={DEEPGRAM_MODEL}"),
    }
}

/// Reads `results.channels[0].alternatives[0].transcript` from the answer.
fn transcript_of(answer: &Value) -> Option<(&str, Option<&str>)> {
    let channel = answer.get("results")?.get("channels")?.get(0)?;
    let alternative = channel.get("alternatives")?.get(0)?;
    let text = alternative.get("transcript")?.as_str()?;
    let detected = channel.get("detected_language").and_then(Value::as_str);
    Some((text, detected))
}

#[async_trait]
impl Transcriber for Deepgram {
    async fn transcribe(&self, audio: &AudioInput, opts: &Opts) -> Result<TranscriptResult, VoiceError> {
        let path = listen_path(opts.language.as_deref());
        let request =
            Request { path: &path, content_type: audio.mime.as_str().to_owned(), body: audio.bytes.clone() };
        let answer = remote::post_json(&self.cfg, request).await?;
        let (text, detected) = transcript_of(&answer).ok_or(VoiceError::Malformed)?;
        Ok(TranscriptResult {
            text: text.to_owned(),
            language: detected.map(str::to_owned).or_else(|| opts.language.clone()),
            provider: VoiceProvider::Deepgram,
        })
    }
}
