//! Dictation for Dirigent (P5 PFM3): the `Transcriber` trait, the `OpenAI`, Groq and Deepgram providers, the local
//! model path and the audio decoders. The tests never reach a real provider: base URLs are injected.
//!
//! The in-process model needs the `voice-local` feature, which is off by default; `local_compiled` reports it.

pub mod decode;
pub mod deepgram;
pub mod error;
pub mod groq;
pub mod local;
pub mod model;
pub mod openai;
pub mod realtime;
pub mod remote;
pub mod transcriber;

pub use error::VoiceError;
pub use transcriber::{AudioInput, AudioMime, Opts, Transcriber};

use dirigent_types::{VoiceProvider, VoiceSettings};

/// True when this build links the in-process whisper model (`voice-local`).
#[must_use]
pub const fn local_compiled() -> bool {
    cfg!(feature = "voice-local")
}

/// Chooses the provider of one dictation request. `keyed` lists the remote providers that have a key stored, in
/// [`VoiceProvider`] order; `local_ready` says the local model can run now.
///
/// An explicitly chosen `Local` wins when it is ready. Otherwise the chosen remote provider wins when it has a key,
/// then the first remote provider with a key, then `Local` when it is ready.
///
/// # Errors
/// [`VoiceError::NoProvider`] when no provider can run.
pub fn default_provider(
    settings: &VoiceSettings,
    keyed: &[VoiceProvider],
    local_ready: bool,
) -> Result<VoiceProvider, VoiceError> {
    match settings.provider {
        VoiceProvider::Local if local_ready => return Ok(VoiceProvider::Local),
        chosen if keyed.contains(&chosen) => return Ok(chosen),
        _ => {}
    }
    if let Some(first) = keyed.first() {
        return Ok(*first);
    }
    if local_ready {
        return Ok(VoiceProvider::Local);
    }
    Err(VoiceError::NoProvider)
}
