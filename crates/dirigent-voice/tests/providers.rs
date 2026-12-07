//! Acceptance tests 1 to 5 of PFM3: remote provider requests against a local stub, redaction, timeout, retry and the
//! provider selection. The stub listens on 127.0.0.1 only; no test reaches a real provider.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dirigent_types::{VoiceProvider, VoiceSettings};
use dirigent_voice::deepgram::Deepgram;
use dirigent_voice::groq::Groq;
use dirigent_voice::openai::OpenAi;
use dirigent_voice::remote::{ApiKey, AuthScheme, RemoteConfig};
use dirigent_voice::{AudioInput, AudioMime, Opts, Transcriber, VoiceError, default_provider};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the stub answers to one request.
#[derive(Clone, Copy)]
enum Reply {
    /// A status and a JSON body.
    Json(u16, &'static str),
    /// Never answers; the client's timeout must fire.
    Hang,
}

/// One request the stub received.
#[derive(Debug, Clone)]
struct Seen {
    request_line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    /// The first header named `name` (lower case), if any.
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// A 127.0.0.1 server that answers from a script in order (the last entry repeats) and records each request.
struct Stub {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Stub {
    async fn start(script: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr: SocketAddr = listener.local_addr().expect("addr");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let index = {
                    let guard = log.lock().unwrap();
                    let index = guard.len();
                    index.min(script.len() - 1)
                };
                let reply = script[index];
                let log = Arc::clone(&log);
                tokio::spawn(async move {
                    let Some(request) = read_request(&mut socket).await else { return };
                    log.lock().unwrap().push(request);
                    match reply {
                        Reply::Hang => tokio::time::sleep(Duration::from_secs(60)).await,
                        Reply::Json(code, body) => {
                            let head = format!(
                                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = socket.write_all(head.as_bytes()).await;
                            let _ = socket.write_all(body.as_bytes()).await;
                        }
                    }
                });
            }
        });
        Self { base: format!("http://{addr}"), seen }
    }

    fn requests(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

/// Reads one request: the head up to the blank line, then `Content-Length` bytes of body.
async fn read_request(socket: &mut TcpStream) -> Option<Seen> {
    let mut buf = Vec::new();
    let head_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        let mut tmp = [0_u8; 4096];
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned())))
        .collect();
    let len = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let mut tmp = [0_u8; 4096];
        let n = socket.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let end = buf.len().min(head_end + len);
    Some(Seen { request_line, headers, body: buf[head_end..end].to_vec() })
}

/// A synthetic key, built at run time so no key-shaped text sits in the repository.
fn test_key() -> String {
    ["fixture", "-", &"k".repeat(16)].concat()
}

/// A short WAV-shaped fixture for the remote providers (they receive the bytes unchanged).
fn webm_fixture() -> AudioInput {
    AudioInput { mime: AudioMime::Webm, bytes: b"\x1aE\xdf\xa3synthetic-webm-fixture".to_vec() }
}

/// A fast configuration for the stub: a short timeout and no backoff.
fn cfg(base: &str, scheme: AuthScheme) -> RemoteConfig {
    RemoteConfig {
        base_url: base.to_owned(),
        key: ApiKey::new(test_key()),
        timeout: Duration::from_millis(200),
        backoff: Duration::ZERO,
        scheme,
    }
}

const TEXT_OK: &str = r#"{"text":"hello there","language":"en"}"#;
const DEEPGRAM_OK: &str =
    r#"{"results":{"channels":[{"detected_language":"en","alternatives":[{"transcript":"hello there"}]}]}}"#;

// Acceptance 1: each remote provider posts to the documented path with its model and content type, and parses the
// canned JSON into a TranscriptResult.
#[tokio::test]
async fn openai_request_has_documented_path_model_and_multipart() {
    let stub = Stub::start(vec![Reply::Json(200, TEXT_OK)]).await;
    let provider = OpenAi::new(cfg(&stub.base, AuthScheme::Bearer));
    let result = provider.transcribe(&webm_fixture(), &Opts::default()).await.expect("transcribe");
    assert_eq!(result.text, "hello there");
    assert_eq!(result.provider, VoiceProvider::OpenAi);
    let seen = stub.requests();
    assert_eq!(seen[0].request_line, "POST /v1/audio/transcriptions HTTP/1.1");
    assert!(seen[0].header("content-type").unwrap_or_default().starts_with("multipart/form-data"));
    let body = String::from_utf8_lossy(&seen[0].body);
    assert!(body.contains("gpt-4o-mini-transcribe"), "model field missing");
    assert!(body.contains("name=\"file\""), "file part missing");
}

#[tokio::test]
async fn groq_request_has_documented_path_and_model() {
    let stub = Stub::start(vec![Reply::Json(200, TEXT_OK)]).await;
    let provider = Groq::new(cfg(&stub.base, AuthScheme::Bearer));
    let result = provider.transcribe(&webm_fixture(), &Opts::default()).await.expect("transcribe");
    assert_eq!(result.provider, VoiceProvider::Groq);
    let seen = stub.requests();
    assert_eq!(seen[0].request_line, "POST /openai/v1/audio/transcriptions HTTP/1.1");
    assert!(String::from_utf8_lossy(&seen[0].body).contains("whisper-large-v3-turbo"));
}

#[tokio::test]
async fn deepgram_request_has_query_model_and_audio_content_type() {
    let stub = Stub::start(vec![Reply::Json(200, DEEPGRAM_OK)]).await;
    let provider = Deepgram::new(cfg(&stub.base, AuthScheme::Token));
    let audio = webm_fixture();
    let result = provider.transcribe(&audio, &Opts::default()).await.expect("transcribe");
    assert_eq!(result.text, "hello there");
    assert_eq!(result.provider, VoiceProvider::Deepgram);
    let seen = stub.requests();
    assert_eq!(seen[0].request_line, "POST /v1/listen?model=nova-3 HTTP/1.1");
    assert_eq!(seen[0].header("content-type"), Some("audio/webm"));
    assert_eq!(seen[0].body, audio.bytes, "Deepgram takes the recording as the raw body");
}

// Acceptance 2: the key is redacted in Debug output; a positive control shows the marker is printed where a value would be.
#[test]
fn key_is_redacted_in_debug_output() {
    let key = test_key();
    let config = RemoteConfig::new("https://example.invalid", ApiKey::new(key.clone()), AuthScheme::Bearer);
    let debug_key = format!("{:?}", ApiKey::new(key.clone()));
    let debug_config = format!("{config:?}");
    let debug_provider = format!("{:?}", OpenAi::new(config));
    for text in [&debug_key, &debug_config, &debug_provider] {
        assert!(!text.contains(&key), "key leaked into Debug output: {text}");
    }
    // Positive control: the marker is present, so the absence above is not an empty string.
    assert!(debug_key.contains("<redacted>"), "{debug_key}");
}

// Acceptance 2b: the key is sent only in the Authorization header of the provider's own origin.
#[tokio::test]
async fn key_is_sent_only_in_authorization_header() {
    let stub = Stub::start(vec![Reply::Json(200, TEXT_OK)]).await;
    let provider = OpenAi::new(cfg(&stub.base, AuthScheme::Bearer));
    provider.transcribe(&webm_fixture(), &Opts::default()).await.expect("transcribe");
    let seen = stub.requests();
    let expected = format!("Bearer {}", test_key());
    assert_eq!(seen[0].header("authorization"), Some(expected.as_str()));
    assert!(!seen[0].request_line.contains(&test_key()), "key in the URL");
}

// Acceptance 3: a provider that never answers is cut off by the timeout with VoiceError::Timeout, far inside 31 s.
#[tokio::test]
async fn hanging_provider_times_out() {
    let stub = Stub::start(vec![Reply::Hang]).await;
    let provider = OpenAi::new(cfg(&stub.base, AuthScheme::Bearer));
    let started = Instant::now();
    let err = provider.transcribe(&webm_fixture(), &Opts::default()).await.expect_err("must time out");
    assert_eq!(err, VoiceError::Timeout);
    assert!(started.elapsed() < Duration::from_secs(31));
}

// Acceptance 4: a 503 is retried once; the second answer is used and the stub saw two requests.
#[tokio::test]
async fn retries_once_on_503_then_succeeds() {
    let stub = Stub::start(vec![Reply::Json(503, "{}"), Reply::Json(200, TEXT_OK)]).await;
    let provider = OpenAi::new(cfg(&stub.base, AuthScheme::Bearer));
    let result = provider.transcribe(&webm_fixture(), &Opts::default()).await.expect("retry succeeds");
    assert_eq!(result.text, "hello there");
    assert_eq!(stub.requests().len(), 2);
}

// A non-retryable answer is not retried: a 400 is one request and a Status error.
#[tokio::test]
async fn client_error_is_not_retried() {
    let stub = Stub::start(vec![Reply::Json(400, "{}"), Reply::Json(200, TEXT_OK)]).await;
    let provider = OpenAi::new(cfg(&stub.base, AuthScheme::Bearer));
    let err = provider.transcribe(&webm_fixture(), &Opts::default()).await.expect_err("400 fails");
    assert_eq!(err, VoiceError::Status(400));
    assert_eq!(stub.requests().len(), 1);
}

// Acceptance 5: no key and no local model gives NoProvider; a stored key selects that provider.
#[test]
fn no_key_and_no_model_gives_no_provider() {
    let settings = VoiceSettings { provider: VoiceProvider::Local, ..VoiceSettings::default() };
    assert_eq!(default_provider(&settings, &[], false), Err(VoiceError::NoProvider));
}

#[test]
fn stored_key_selects_that_provider() {
    let settings = VoiceSettings { provider: VoiceProvider::Groq, ..VoiceSettings::default() };
    assert_eq!(default_provider(&settings, &[VoiceProvider::Groq], false), Ok(VoiceProvider::Groq));
    assert_eq!(
        default_provider(&settings, &[VoiceProvider::OpenAi, VoiceProvider::Deepgram], false),
        Ok(VoiceProvider::OpenAi),
        "without a key for the chosen provider, the first keyed one is used"
    );
}
