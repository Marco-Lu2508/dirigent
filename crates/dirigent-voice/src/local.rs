//! The in-process provider. The model file is checked first. The whisper binding is not linked in any build yet, so a
//! ready model answers `Unsupported` instead of invented text; see docs/features/dictation.md.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use dirigent_types::{TranscriptResult, VoiceProvider};

use crate::decode;
use crate::error::VoiceError;
use crate::transcriber::{AudioInput, Opts, Transcriber};

/// The local provider for one model file.
#[derive(Debug, Clone)]
pub struct LocalTranscriber {
    model: PathBuf,
}

impl LocalTranscriber {
    /// Uses the model at `model`; the file is checked on each call, not at construction.
    #[must_use]
    pub const fn new(model: PathBuf) -> Self {
        Self { model }
    }
}

#[async_trait]
impl Transcriber for LocalTranscriber {
    async fn transcribe(&self, audio: &AudioInput, opts: &Opts) -> Result<TranscriptResult, VoiceError> {
        let model = self.model.clone();
        let audio = audio.clone();
        let language = opts.language.clone();
        // Decoding and model inference are CPU work: they run on the blocking pool, not the async runtime.
        tokio::task::spawn_blocking(move || run(&model, &audio, language))
            .await
            .map_err(|_| VoiceError::Internal)?
    }
}

/// The blocking part: the model check, the decode, then the inference.
fn run(model: &Path, audio: &AudioInput, language: Option<String>) -> Result<TranscriptResult, VoiceError> {
    if !model.is_file() {
        return Err(VoiceError::ModelMissing);
    }
    let samples = decode::to_mono_16k(audio)?;
    infer(model, &samples, language)
}

/// Runs the model on mono samples. Unverified: the `voice-local` build has no whisper binding linked yet.
#[cfg(feature = "voice-local")]
fn infer(_model: &Path, _samples: &[f32], _language: Option<String>) -> Result<TranscriptResult, VoiceError> {
    Err(VoiceError::Unsupported("the whisper binding is not linked in this build"))
}

/// Without the `voice-local` feature no model runs.
#[cfg(not(feature = "voice-local"))]
fn infer(_model: &Path, _samples: &[f32], _language: Option<String>) -> Result<TranscriptResult, VoiceError> {
    Err(VoiceError::Unsupported("built without the voice-local feature"))
}

/// The provider a local result names.
pub const PROVIDER: VoiceProvider = VoiceProvider::Local;
