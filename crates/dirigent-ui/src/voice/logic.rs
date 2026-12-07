//! Pure dictation logic: the recording state machine, the caret insert, the button visibility rule and the
//! multipart body of the transcribe upload. Nothing here touches the DOM, so the tests in
//! `tests/voice_state.rs` include this file by path and run natively.

use dirigent_protocol::api::VoiceStatus;
use dirigent_types::VoiceProvider;

/// Why a dictation attempt failed. Each reason maps to one message key of the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailReason {
    /// The browser refused the microphone (permission denied or no secure context).
    MicDenied,
    /// No dictation provider is available on the server.
    NoProvider,
    /// The server answered `Unsupported` for the request (for example `WebM` on a provider that does not take it).
    Unsupported,
    /// Any other failure of the upload or the recorder.
    Failed,
}

impl FailReason {
    /// The catalogue key of the message shown for this failure.
    #[must_use]
    pub fn message_key(self) -> &'static str {
        match self {
            Self::MicDenied => "voice.mic_denied",
            Self::NoProvider => "voice.no_provider",
            Self::Unsupported => "voice.unsupported",
            Self::Failed => "voice.failed",
        }
    }
}

/// The dictation state of the composer button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecState {
    /// Nothing happens; a press starts a recording.
    Idle,
    /// The microphone is open and chunks are arriving.
    Recording,
    /// The recording was stopped and is being sent to the server.
    Uploading,
    /// The transcript was inserted.
    Done,
    /// The attempt failed; the reason selects the message.
    Failed(FailReason),
}

/// Inputs of the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecEvent {
    /// The user pressed the button.
    Press,
    /// The microphone request was refused.
    Denied,
    /// The server answered with the transcript.
    Uploaded,
    /// The upload failed with this reason.
    UploadFailed(FailReason),
    /// The recorder failed while recording.
    RecorderError,
    /// The user dismissed a finished or failed attempt.
    Reset,
}

/// One step of the dictation state machine. `None` means the event does nothing in this state.
#[must_use]
pub fn step(state: RecState, event: RecEvent) -> Option<RecState> {
    use RecEvent as E;
    use RecState as S;
    match (state, event) {
        (S::Idle, E::Press) => Some(S::Recording),
        (S::Recording, E::Press) => Some(S::Uploading),
        (S::Recording, E::Denied) => Some(S::Failed(FailReason::MicDenied)),
        (S::Recording, E::RecorderError) => Some(S::Failed(FailReason::Failed)),
        (S::Uploading, E::Uploaded) => Some(S::Done),
        (S::Uploading, E::UploadFailed(reason)) => Some(S::Failed(reason)),
        (S::Done | S::Failed(_), E::Reset) => Some(S::Idle),
        _ => None,
    }
}

/// Inserts `add` at the caret. The caret is a UTF-16 offset, as the DOM reports it. Returns the new text and the
/// caret placed after the inserted text. A caret past the end is clamped to the end.
#[must_use]
pub fn insert_at(text: &str, caret: usize, add: &str) -> (String, usize) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let at = caret.min(units.len());
    let added: Vec<u16> = add.encode_utf16().collect();
    let mut out = Vec::with_capacity(units.len() + added.len());
    out.extend_from_slice(&units[..at]);
    out.extend_from_slice(&added);
    out.extend_from_slice(&units[at..]);
    (String::from_utf16_lossy(&out), at + added.len())
}

/// The button shows only when at least one provider reports itself available. Without a status there is nothing to
/// offer, so the button stays hidden.
#[must_use]
pub fn button_visible(status: Option<&VoiceStatus>) -> bool {
    status.is_some_and(|status| status.providers.iter().any(|provider| provider.available))
}

/// The settings value of a dictation provider, as the server's `VoiceProvider` serialises it.
#[must_use]
pub fn provider_tag(provider: VoiceProvider) -> &'static str {
    match provider {
        VoiceProvider::Local => "local",
        VoiceProvider::OpenAi => "openai",
        VoiceProvider::Groq => "groq",
        VoiceProvider::Deepgram => "deepgram",
    }
}

/// The merge patch that selects `provider` as the dictation provider.
#[must_use]
pub fn provider_patch(provider: VoiceProvider) -> serde_json::Value {
    serde_json::json!({ "voice": { "provider": provider_tag(provider) } })
}

/// True when a `getUserMedia` error name means the user or the browser refused the microphone.
#[must_use]
pub fn is_denial_name(name: &str) -> bool {
    matches!(name, "NotAllowedError" | "PermissionDeniedError" | "SecurityError")
}

/// The dictation fields of the application state, updated by the server's voice events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VoiceUi {
    /// Progress of the local model download, percent, when one reports.
    pub download_percent: Option<u8>,
}

impl VoiceUi {
    /// Applies one server voice event.
    pub fn apply(&mut self, event: &dirigent_types::VoiceEvent) {
        match event {
            dirigent_types::VoiceEvent::LocalModelProgress { percent } => {
                self.download_percent = Some((*percent).min(100));
            }
        }
    }
}

/// Picks a multipart boundary that does not occur in the audio. The boundary is short, ASCII and deterministic.
#[must_use]
pub fn pick_boundary(audio: &[u8]) -> String {
    let mut counter: u32 = 0;
    loop {
        let candidate = format!("dirigent-dictation-{counter:08x}");
        if !contains(audio, candidate.as_bytes()) {
            return candidate;
        }
        counter += 1;
    }
}

/// Builds a `multipart/form-data` body with one `file` part of `audio/webm`.
#[must_use]
pub fn multipart_body(boundary: &str, audio: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(audio.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"file\"; filename=\"dictation.webm\"\r\n");
    body.extend_from_slice(b"Content-Type: audio/webm\r\n\r\n");
    body.extend_from_slice(audio);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// True when `needle` occurs in `haystack`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|window| window == needle)
}
