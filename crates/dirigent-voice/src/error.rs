//! Errors of dictation. No message holds a key, a file path or a provider's response body, so every message is safe to
//! show in the UI and to log.

use thiserror::Error;

/// Errors of the voice service.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VoiceError {
    /// No provider has a stored key and the local model is not available.
    #[error("no dictation provider is configured")]
    NoProvider,
    /// The chosen remote provider has no key stored.
    #[error("no API key is stored for this provider")]
    NoKey,
    /// The local model file is not on disk.
    #[error("the local model is not downloaded")]
    ModelMissing,
    /// The model name is not a plain catalogue name.
    #[error("the model name is not a plain name")]
    InvalidModel,
    /// The provider did not answer within the timeout.
    #[error("the provider did not answer in time")]
    Timeout,
    /// The provider answered with a non-success status.
    #[error("the provider answered with status {0}")]
    Status(u16),
    /// The connection to the provider failed.
    #[error("could not reach the provider")]
    Transport,
    /// The provider's answer is not the expected JSON.
    #[error("the provider answer is malformed")]
    Malformed,
    /// The audio could not be decoded.
    #[error("could not decode the audio: {0}")]
    Decode(&'static str),
    /// The format or feature is not available in this build.
    #[error("not supported: {0}")]
    Unsupported(&'static str),
    /// A worker task of the service stopped before it answered.
    #[error("the dictation worker stopped")]
    Internal,
}
