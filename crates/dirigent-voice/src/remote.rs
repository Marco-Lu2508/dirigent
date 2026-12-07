//! HTTP path shared by the remote providers. The client follows the forge client's rules: no redirects, no proxy from
//! the environment, a total timeout per request. The key goes only into the `Authorization` header of the provider's
//! own base URL. One retry follows a 429 or a 5xx answer, after an injectable backoff.

use std::fmt;
use std::time::Duration;

use dirigent_types::{TranscriptResult, VoiceProvider};
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use reqwest::redirect::Policy;
use serde_json::Value;

use crate::error::VoiceError;
use crate::transcriber::{AudioInput, AudioMime, Opts};

/// Time allowed for one request, including the upload and the answer.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// Wait before the single retry of a 429 or 5xx answer.
pub const DEFAULT_BACKOFF: Duration = Duration::from_secs(1);
/// Largest answer body the client reads.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// Boundary of the multipart bodies this module writes.
const BOUNDARY: &str = "dirigent-voice-boundary-7c1e2b";

/// A provider key. `Debug` prints a fixed marker, so a key never reaches a log or a panic message.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Wraps a key read from the secrets store.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The key text. Only the request builder calls this.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

/// How the provider expects the key in the `Authorization` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthScheme {
    /// `Authorization: Bearer <key>`.
    Bearer,
    /// `Authorization: Token <key>`, the form Deepgram uses.
    Token,
}

/// Where and how one remote provider is called. Tests point `base_url` at a local stub server.
#[derive(Debug, Clone)]
pub struct RemoteConfig {
    /// Origin of the provider, without a trailing slash, for example `https://api.openai.com`.
    pub base_url: String,
    /// The provider key.
    pub key: ApiKey,
    /// Total time allowed per request.
    pub timeout: Duration,
    /// Wait before the single retry.
    pub backoff: Duration,
    /// Header scheme of the key.
    pub scheme: AuthScheme,
}

impl RemoteConfig {
    /// The production settings for `base_url`: the default timeout and backoff.
    #[must_use]
    pub fn new(base_url: &str, key: ApiKey, scheme: AuthScheme) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            key,
            timeout: DEFAULT_TIMEOUT,
            backoff: DEFAULT_BACKOFF,
            scheme,
        }
    }
}

/// One outgoing request: the path with its query, the content type and the body.
pub struct Request<'a> {
    /// Path and query, starting with `/`.
    pub path: &'a str,
    /// The full `Content-Type` value.
    pub content_type: String,
    /// The request body.
    pub body: Vec<u8>,
}

/// Sends `req` with the retry rule and returns the parsed JSON answer.
///
/// # Errors
/// [`VoiceError::Timeout`] when the timeout passes, [`VoiceError::Status`] for a final non-success answer,
/// [`VoiceError::Transport`] when the connection fails, [`VoiceError::Malformed`] for a body that is not JSON.
pub async fn post_json(cfg: &RemoteConfig, req: Request<'_>) -> Result<Value, VoiceError> {
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .timeout(cfg.timeout)
        .build()
        .map_err(|_| VoiceError::Transport)?;
    let url = format!("{}{}", cfg.base_url, req.path);
    let auth = authorization(cfg)?;
    let mut attempt = 0_u8;
    loop {
        let response = client
            .post(&url)
            .header(AUTHORIZATION, auth.clone())
            .header(CONTENT_TYPE, req.content_type.as_str())
            .body(req.body.clone())
            .send()
            .await
            .map_err(|err| map_transport(&err))?;
        let status = response.status().as_u16();
        if (status == 429 || status >= 500) && attempt == 0 {
            attempt += 1;
            tokio::time::sleep(cfg.backoff).await;
            continue;
        }
        if !response.status().is_success() {
            return Err(VoiceError::Status(status));
        }
        let bytes = response.bytes().await.map_err(|err| map_transport(&err))?;
        if bytes.len() > MAX_RESPONSE_BYTES {
            return Err(VoiceError::Malformed);
        }
        return serde_json::from_slice(&bytes).map_err(|_| VoiceError::Malformed);
    }
}

/// Builds the `Authorization` value. The key is embedded here only; the error does not name it.
fn authorization(cfg: &RemoteConfig) -> Result<HeaderValue, VoiceError> {
    let prefix = match cfg.scheme {
        AuthScheme::Bearer => "Bearer ",
        AuthScheme::Token => "Token ",
    };
    let mut value =
        HeaderValue::from_str(&format!("{prefix}{}", cfg.key.expose())).map_err(|_| VoiceError::Malformed)?;
    value.set_sensitive(true);
    Ok(value)
}

/// Maps a reqwest failure: a timeout keeps its own variant, anything else is a transport failure.
fn map_transport(err: &reqwest::Error) -> VoiceError {
    if err.is_timeout() { VoiceError::Timeout } else { VoiceError::Transport }
}

/// Builds a `multipart/form-data` body with text fields and one `file` part. Returns the body and its content type.
#[must_use]
pub fn multipart_body(fields: &[(&str, String)], audio: &AudioInput) -> (Vec<u8>, String) {
    let mut body = Vec::with_capacity(audio.bytes.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    }
    let file_name = match audio.mime {
        AudioMime::Webm => "dictation.webm",
        AudioMime::Wav => "dictation.wav",
    };
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: {}\r\n\r\n",
            audio.mime.as_str()
        )
        .as_bytes(),
    );
    body.extend_from_slice(&audio.bytes);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={BOUNDARY}"))
}

/// Posts a multipart transcription request (`OpenAI` and Groq shape) and reads the `text` field of the answer.
///
/// # Errors
/// As [`post_json`], plus [`VoiceError::Malformed`] when the answer has no `text` string.
pub async fn transcribe_multipart(
    cfg: &RemoteConfig,
    provider: VoiceProvider,
    path: &str,
    model: &str,
    audio: &AudioInput,
    opts: &Opts,
) -> Result<TranscriptResult, VoiceError> {
    let mut fields = vec![("model", model.to_owned())];
    if let Some(language) = &opts.language {
        fields.push(("language", language.clone()));
    }
    let (body, content_type) = multipart_body(&fields, audio);
    let answer = post_json(cfg, Request { path, content_type, body }).await?;
    let text = answer.get("text").and_then(Value::as_str).ok_or(VoiceError::Malformed)?;
    Ok(TranscriptResult {
        text: text.to_owned(),
        language: answer
            .get("language")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| opts.language.clone()),
        provider,
    })
}
