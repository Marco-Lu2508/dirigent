//! Dictation routes (P5 PFM3): `POST /api/v1/voice/transcribe` and `GET /api/v1/voice/status`.
//!
//! The upload is read as a stream and refused with 413 as soon as it passes 25 MiB; an audio type other than
//! `audio/webm` or `audio/wav` is refused with 415 before any byte of it is read. Provider keys come from the secret
//! store; no error names a key, a path or a provider's answer.

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use dirigent_protocol::api::{ApiError, ErrorCode, LocalModelStatus, VoiceProviderStatus, VoiceStatus};
use dirigent_protocol::routes;
use dirigent_types::{TranscriptResult, VoiceProvider};
use dirigent_voice::deepgram::Deepgram;
use dirigent_voice::groq::Groq;
use dirigent_voice::local::LocalTranscriber;
use dirigent_voice::model::{model_path, model_present};
use dirigent_voice::openai::OpenAi;
use dirigent_voice::remote::ApiKey;
use dirigent_voice::{AudioInput, AudioMime, Opts, Transcriber, VoiceError, local_compiled};

use crate::app::AppState;
use crate::error::HttpError;

/// Largest recording accepted by the transcribe route.
pub const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;
/// Extra room for the multipart framing around the recording; the stream is cut at this total.
const FRAMING_SLACK_BYTES: usize = 64 * 1024;
/// Secret-store scope of the dictation provider keys.
const KEY_SCOPE: &str = "voice";

/// The voice routes.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            routes::VOICE_TRANSCRIBE,
            post(transcribe).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES + FRAMING_SLACK_BYTES)),
        )
        .route(routes::VOICE_STATUS, get(status))
        .route(routes::VOICE_LOCAL_MODEL, get(local_model_status).post(local_model_download))
}

/// `POST /api/v1/voice/transcribe`: one `file` field with the recording; answers the [`TranscriptResult`].
pub async fn transcribe(State(state): State<AppState>, mut multipart: Multipart) -> Response {
    match transcribe_inner(&state, &mut multipart).await {
        Ok(result) => Json(result).into_response(),
        Err(refusal) => refusal,
    }
}

/// Reads the form, picks the provider and runs it. Every refusal is returned as a ready response.
#[allow(clippy::result_large_err)] // The refusal is a finished axum response; boxing it adds nothing.
async fn transcribe_inner(state: &AppState, multipart: &mut Multipart) -> Result<TranscriptResult, Response> {
    let audio = read_audio(multipart).await?;
    let settings = state.settings.get();
    let voice = &settings.voice;
    let keyed = keyed_providers(state);
    let local_ready = local_ready(state, &voice.local_model);
    let provider = select_provider(voice.provider, &keyed, local_ready).map_err(|err| voice_refusal(&err))?;
    let transcriber: Box<dyn Transcriber> = match provider {
        VoiceProvider::Local => {
            let path =
                model_path(&state.config.data_dir, &voice.local_model).map_err(|err| voice_refusal(&err))?;
            Box::new(LocalTranscriber::new(path))
        }
        remote => {
            let key = stored_key(state, remote).ok_or_else(|| voice_refusal(&VoiceError::NoKey))?;
            match remote {
                VoiceProvider::OpenAi => Box::new(OpenAi::production(key)),
                VoiceProvider::Groq => Box::new(Groq::production(key)),
                _ => Box::new(Deepgram::production(key)),
            }
        }
    };
    let opts = Opts { language: voice.language.clone() };
    transcriber.transcribe(&audio, &opts).await.map_err(|err| voice_refusal(&err))
}

/// Reads the `file` field. The type is checked before the first byte; the size is checked as each chunk arrives.
#[allow(clippy::result_large_err)] // The refusal is a finished axum response; boxing it adds nothing.
async fn read_audio(multipart: &mut Multipart) -> Result<AudioInput, Response> {
    while let Some(mut field) = multipart.next_field().await.map_err(|err| multipart_refusal(&err))? {
        if field.name() != Some("file") {
            continue;
        }
        let mime = field.content_type().and_then(AudioMime::from_content_type).ok_or_else(|| {
            refuse(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                ErrorCode::Unsupported,
                "audio must be audio/webm or audio/wav",
            )
        })?;
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(|err| multipart_refusal(&err))? {
            if bytes.len() + chunk.len() > MAX_UPLOAD_BYTES {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(AudioInput { mime, bytes });
    }
    Err(refuse(StatusCode::BAD_REQUEST, ErrorCode::BadRequest, "the form has no file field"))
}

/// `GET /api/v1/voice/status`: whether each provider can run now, with a stable reason when it cannot.
pub async fn status(State(state): State<AppState>) -> Json<VoiceStatus> {
    let settings = state.settings.get();
    let local_reason = if !local_backend_linked() {
        Some("unsupported")
    } else if !local_compiled() {
        Some("not_compiled")
    } else if !local_ready(&state, &settings.voice.local_model) {
        Some("model_missing")
    } else {
        None
    };
    let mut providers = vec![provider_status(VoiceProvider::Local, local_reason)];
    for remote in [VoiceProvider::OpenAi, VoiceProvider::Groq, VoiceProvider::Deepgram] {
        let reason = if stored_key(&state, remote).is_some() { None } else { Some("no_key") };
        providers.push(provider_status(remote, reason));
    }
    Json(VoiceStatus { providers })
}

/// `GET /api/v1/voice/local-model`: whether the configured local model file is on disk, and its size. The path is
/// never sent.
pub async fn local_model_status(State(state): State<AppState>) -> Json<LocalModelStatus> {
    let name = state.settings.get().voice.local_model.clone();
    let size_bytes = model_path(&state.config.data_dir, &name)
        .ok()
        .and_then(|path| std::fs::metadata(path).ok())
        .filter(std::fs::Metadata::is_file)
        .map(|meta| meta.len());
    Json(LocalModelStatus { present: size_bytes.is_some(), size_bytes })
}

/// `POST /api/v1/voice/local-model`: no pinned download entry (URL and SHA-256 of the model file) is registered yet,
/// so nothing is fetched and the route answers 422 `unsupported`. The body is not read.
pub async fn local_model_download() -> Response {
    refuse(
        StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::Unsupported,
        "the local model cannot be downloaded: no download entry is registered yet",
    )
}

/// One provider's entry: available exactly when there is no reason.
fn provider_status(id: VoiceProvider, reason: Option<&str>) -> VoiceProviderStatus {
    VoiceProviderStatus { id, available: reason.is_none(), reason: reason.map(str::to_owned) }
}

/// True when local inference can actually run in this build. The `voice-local` feature currently links no
/// whisper binding: `dirigent_voice::local::infer` answers `Unsupported` in both cfgs (with and without the
/// feature). Feature flag plus a model file on disk therefore must never report Local as available; this
/// flips to `true` only together with a real binding in `dirigent-voice`.
fn local_backend_linked() -> bool {
    false
}

/// True when the named local model can run now: a linked backend, the feature compiled, and the model file
/// on disk.
fn local_ready(state: &AppState, model: &str) -> bool {
    local_backend_linked() && local_compiled() && model_present(&state.config.data_dir, model)
}

/// Chooses the provider of one dictation request — strictly the explicitly chosen one, never a fallback.
///
/// The settings picker is a binding choice, not a hint: `Local` runs only locally and is refused honestly
/// when local cannot run (microphone audio is never sent to a remote provider the user did not pick). A
/// chosen remote provider runs only when it is explicitly configured (a key is stored for exactly it);
/// another provider's key never substitutes silently.
///
/// # Errors
///
/// [`VoiceError::Unsupported`] when `Local` is chosen but cannot run now; [`VoiceError::NoKey`] when the
/// chosen remote provider has no key stored.
fn select_provider(
    chosen: VoiceProvider,
    keyed: &[VoiceProvider],
    local_ready: bool,
) -> Result<VoiceProvider, VoiceError> {
    match chosen {
        VoiceProvider::Local => {
            if local_ready {
                Ok(VoiceProvider::Local)
            } else {
                Err(VoiceError::Unsupported(
                    "local dictation is chosen but no local model can run in this build",
                ))
            }
        }
        remote if keyed.contains(&remote) => Ok(remote),
        _ => Err(VoiceError::NoKey),
    }
}

/// The remote providers that have a key stored, in `VoiceProvider` order. A store that cannot be read counts as no key.
fn keyed_providers(state: &AppState) -> Vec<VoiceProvider> {
    [VoiceProvider::OpenAi, VoiceProvider::Groq, VoiceProvider::Deepgram]
        .into_iter()
        .filter(|provider| stored_key(state, *provider).is_some())
        .collect()
}

/// The key of one remote provider, or `None` when none is stored or the store is unavailable.
pub(crate) fn stored_key(state: &AppState, provider: VoiceProvider) -> Option<ApiKey> {
    let secrets = state.forge.secrets().ok()?;
    let name = match provider {
        VoiceProvider::OpenAi => "openai",
        VoiceProvider::Groq => "groq",
        VoiceProvider::Deepgram => "deepgram",
        VoiceProvider::Local => return None,
    };
    let Ok(bytes) = secrets.get(KEY_SCOPE, name) else { return None };
    let text = std::str::from_utf8(&bytes).ok()?;
    (!text.is_empty()).then(|| ApiKey::new(text))
}

/// A `415`-style or `413`-style refusal with the stable error body.
fn refuse(status: StatusCode, code: ErrorCode, message: &str) -> Response {
    (status, Json(ApiError { code, message: message.to_owned() })).into_response()
}

/// The refusal for an oversize recording.
fn too_large() -> Response {
    refuse(StatusCode::PAYLOAD_TOO_LARGE, ErrorCode::BadRequest, "the recording is larger than 25 MiB")
}

/// A multipart framing error: the status the parser chose (413 for an oversize body) with a fixed sentence.
fn multipart_refusal(err: &axum::extract::multipart::MultipartError) -> Response {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        return too_large();
    }
    refuse(StatusCode::BAD_REQUEST, ErrorCode::BadRequest, "the upload is malformed")
}

/// Maps a transcription error to the HTTP error of the route. The messages are the safe `Display` texts.
fn voice_refusal(err: &VoiceError) -> Response {
    let code = match err {
        VoiceError::Decode(_) => ErrorCode::BadRequest,
        VoiceError::Internal => ErrorCode::Internal,
        VoiceError::Timeout | VoiceError::Status(_) | VoiceError::Transport | VoiceError::Malformed => {
            ErrorCode::AgentUnavailable
        }
        _ => ErrorCode::Unsupported,
    };
    HttpError::new(code, err.to_string()).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    // An explicit Local choice with a keyed remote present must refuse, never fall back to remote:
    // selection fails before any transcriber exists, so the remote fixture would see zero hits.
    #[test]
    fn local_choice_never_falls_back_to_a_keyed_remote() {
        let keyed = [VoiceProvider::OpenAi, VoiceProvider::Groq];
        assert!(matches!(
            select_provider(VoiceProvider::Local, &keyed, false),
            Err(VoiceError::Unsupported(_))
        ));
        assert_eq!(select_provider(VoiceProvider::Local, &keyed, true), Ok(VoiceProvider::Local));
    }

    // A chosen remote runs only when exactly it is keyed; another provider's key never substitutes.
    #[test]
    fn remote_choice_needs_its_own_key() {
        assert_eq!(
            select_provider(VoiceProvider::Groq, &[VoiceProvider::Groq], false),
            Ok(VoiceProvider::Groq)
        );
        assert_eq!(
            select_provider(VoiceProvider::Groq, &[VoiceProvider::OpenAi], false),
            Err(VoiceError::NoKey),
            "a different provider's key must not silently take the dictation"
        );
        assert_eq!(select_provider(VoiceProvider::OpenAi, &[], false), Err(VoiceError::NoKey));
    }

    // Local honesty: with no linked whisper binding the status must not report Local available, whatever
    // the feature flag or model file say. `local_backend_linked` is the single gate for that claim.
    #[test]
    fn local_is_not_reported_available_without_a_backend() {
        assert!(!local_backend_linked(), "no whisper binding is linked yet (see local_backend_linked)");
    }
}
