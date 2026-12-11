//! Acceptance 8 of PFM3: the voice routes refuse a wrong audio type with 415 and an oversize body with 413, and the
//! status route lists the providers in order.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::routes::{VOICE_STATUS, VOICE_TRANSCRIBE};
use reqwest::header::CONTENT_TYPE;
use serde_json::Value;
use support::{Client, TestServer};

const BOUNDARY: &str = "dirigent-test-boundary";

/// A multipart body with one `file` part of `mime`.
fn multipart(mime: &str, data: &[u8]) -> Vec<u8> {
    let mut body = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a\"\r\nContent-Type: {mime}\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// Posts a transcription request with the CSRF header and returns the status and the parsed body.
async fn post_audio(client: &Client, mime: &str, data: &[u8]) -> (u16, Value) {
    let resp = client
        .http
        .post(format!("{}{VOICE_TRANSCRIBE}", client.base))
        .header(CSRF_HEADER, &client.csrf)
        .header(CONTENT_TYPE, format!("multipart/form-data; boundary={BOUNDARY}"))
        .body(multipart(mime, data))
        .send()
        .await
        .expect("post");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

// Acceptance 8a: audio/mp3 is refused with 415 before the recording is read.
#[tokio::test]
async fn non_dictation_audio_type_is_415() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = post_audio(&client, "audio/mp3", b"ID3 synthetic").await;
    assert_eq!(status, 415, "{body}");
}

// Positive control for 8a: a permitted type passes the type gate and is refused later (no key, no local model: 422).
#[tokio::test]
async fn permitted_audio_type_passes_the_type_gate() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = post_audio(&client, "audio/wav", b"RIFF synthetic").await;
    assert_eq!(status, 422, "{body}");
}

// Acceptance 8b: a 26 MiB recording is refused with 413.
#[tokio::test]
async fn oversize_recording_is_413() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let data = vec![0_u8; 26 * 1024 * 1024];
    let (status, body) = post_audio(&client, "audio/webm", &data).await;
    assert_eq!(status, 413, "{body}");
}

// The status route answers one entry per provider, in VoiceProvider order, with a reason where unavailable.
#[tokio::test]
async fn status_lists_providers_in_order() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let resp = client.http.get(format!("{}{VOICE_STATUS}", client.base)).send().await.expect("get");
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.expect("json");
    let ids: Vec<&str> =
        body["providers"].as_array().expect("array").iter().map(|p| p["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["local", "openai", "groq", "deepgram"]);
    assert_eq!(body["providers"][1]["available"], false);
    assert_eq!(body["providers"][1]["reason"], "no_key");
    // Local must not claim availability while no whisper backend is linked in this build.
    assert_eq!(body["providers"][0]["available"], false);
    assert_eq!(body["providers"][0]["reason"], "unsupported");
}

// Privacy: with the default (explicit) Local choice and a stored OpenAI key, dictation is refused
// locally with 422 — the recording never falls back to the remote provider. (The production route
// would answer 502 after a real remote attempt; 422 with the local message proves no fallback ran.)
#[tokio::test]
async fn local_choice_with_a_keyed_remote_is_refused_without_fallback() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let secrets = server.app.forge.secrets().expect("secrets");
    secrets.put("voice", "openai", b"fixture-key").expect("store key");
    let (status, body) = post_audio(&client, "audio/wav", b"RIFF synthetic").await;
    assert_eq!(status, 422, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("local"), "honest local refusal expected, got: {message}");
}
