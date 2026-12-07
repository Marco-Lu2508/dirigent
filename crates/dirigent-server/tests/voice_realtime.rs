//! PFM5: the realtime relay route: refusals before the upgrade, auth and Origin, one relay per session, the byte-exact
//! audio path, the start check, the size limit, the clean close and the key that never leaves the server. No real
//! provider is ever called: the provider is the fake of `dirigent_voice::realtime::fake`.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

mod support;

use std::sync::{Mutex, Once, OnceLock};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_voice::realtime::ProviderEvent;
use futures::SinkExt;
use serde_json::{Value, json};
use support::realtime::{Rt, Ws, next, poll, send, try_next, until};
use tokio_tungstenite::tungstenite::Error as WsError;
use tokio_tungstenite::tungstenite::Message;
use tracing_subscriber::fmt::MakeWriter;

/// Every log line the process writes, as JSON lines.
static LOG: OnceLock<Mutex<Vec<u8>>> = OnceLock::new();
static INSTALL: Once = Once::new();

struct Buffer;
impl std::io::Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.get_or_init(|| Mutex::new(Vec::new())).lock().expect("log").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
struct Maker;
impl<'a> MakeWriter<'a> for Maker {
    type Writer = Buffer;
    fn make_writer(&'a self) -> Buffer {
        Buffer
    }
}

/// Installs the global subscriber at the lowest level: the server logs from its own threads.
fn capture_logs() {
    INSTALL.call_once(|| {
        let subscriber = tracing_subscriber::fmt()
            .json()
            .with_writer(Maker)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
    });
}

fn captured() -> String {
    String::from_utf8_lossy(&LOG.get_or_init(|| Mutex::new(Vec::new())).lock().expect("log")).into_owned()
}

/// The HTTP status of a refused upgrade.
fn refused(result: Result<Ws, WsError>) -> u16 {
    match result {
        Err(WsError::Http(response)) => response.status().as_u16(),
        Ok(_) => panic!("the upgrade was accepted"),
        Err(other) => panic!("not an HTTP refusal: {other}"),
    }
}

// 1: no key, or no provider wired: a typed 409 `not_configured` before any upgrade.
#[tokio::test]
async fn without_a_key_or_a_provider_the_route_answers_409_not_configured() {
    for (wired, keyed) in [(true, false), (false, true), (false, false)] {
        let rt = Rt::start(wired, keyed).await;
        let resp = rt.client.http.get(rt.url().replace("ws://", "http://")).send().await.expect("get");
        assert_eq!(resp.status().as_u16(), 409, "wired={wired} keyed={keyed}");
        let body: Value = resp.json().await.expect("json");
        assert_eq!(body["code"], "not_configured");
        assert_eq!(refused(rt.connect_with(&[]).await), 409);
        assert_eq!(rt.fake.connects(), 0);
    }
}

// Positive control for 1: with a key and a provider the same request upgrades.
#[tokio::test]
async fn with_a_key_and_a_provider_the_upgrade_succeeds() {
    let rt = Rt::start(true, true).await;
    assert!(rt.connect_with(&[]).await.is_ok());
}

// Auth: a missing cookie is 401; a foreign Origin is 403; the matching Origin passes.
#[tokio::test]
async fn upgrade_needs_the_paired_cookie_and_a_matching_origin() {
    let rt = Rt::start(true, true).await;
    let anonymous = tokio_tungstenite::connect_async(rt.url()).await.map(|(ws, _)| ws);
    assert_eq!(refused(anonymous), 401);
    assert_eq!(refused(rt.connect_with(&[("origin", "http://evil.example")]).await), 403);
    let own = format!("http://{}", rt.server.addr);
    assert!(rt.connect_with(&[("origin", own.as_str())]).await.is_ok());
}

// One relay per browser session; the slot is free again once the relay ended.
#[tokio::test]
async fn one_relay_per_session() {
    let rt = Rt::start(true, true).await;
    let mut first = rt.open_ready().await;
    assert_eq!(refused(rt.connect_with(&[]).await), 409);
    send(&mut first, &json!({ "type": "stop" })).await;
    assert_eq!(rt.server.app.realtime.active_count(), 1);
    let (closed, _) = until(&mut first, "closed").await;
    assert_eq!(closed["reason"], "stopped");
    poll("the slot to be free", || rt.server.app.realtime.active_count() == 0).await;
}

// 2: audio is forwarded unchanged in both directions (JSON/base64 and binary from the browser, base64 back).
#[tokio::test]
async fn audio_is_forwarded_unchanged_both_ways() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    let pcm: Vec<u8> = (0..=255_u8).cycle().take(4096).collect();
    send(&mut ws, &json!({ "type": "audio", "pcm16_b64": STANDARD.encode(&pcm) })).await;
    ws.send(Message::Binary(pcm.clone().into())).await.expect("binary");
    poll("both frames at the provider", || rt.fake.audio_received().len() == 2).await;
    assert_eq!(rt.fake.audio_received(), vec![pcm.clone(), pcm.clone()]);
    let speech: Vec<u8> = (0..=255_u8).rev().cycle().take(2048).collect();
    rt.fake.push(ProviderEvent::Audio(speech.clone()));
    let (frame, _) = until(&mut ws, "audio").await;
    assert_eq!(STANDARD.decode(frame["pcm16_b64"].as_str().unwrap()).unwrap(), speech);
}

// Start check: a model or voice outside the allow-lists is refused and the provider is never contacted.
#[tokio::test]
async fn start_must_name_an_allowed_model_and_voice() {
    let rt = Rt::start(true, true).await;
    for (model, voice, code) in [("m9", "v1", "model_not_allowed"), ("m1", "v9", "voice_not_allowed")] {
        let mut ws = rt.connect_with(&[]).await.expect("connect");
        send(&mut ws, &json!({ "type": "start", "model": model, "voice": voice })).await;
        let (error, _) = until(&mut ws, "error").await;
        assert_eq!(error["code"], code);
        let (closed, _) = until(&mut ws, "closed").await;
        assert_eq!(closed["reason"], "refused");
        poll("the slot to be free", || rt.server.app.realtime.active_count() == 0).await;
    }
    assert_eq!(rt.fake.connects(), 0);
    let mut ws = rt.connect_with(&[]).await.expect("connect");
    send(&mut ws, &json!({ "type": "audio", "pcm16_b64": "AAA=" })).await;
    let (error, _) = until(&mut ws, "error").await;
    assert_eq!(error["code"], "start_required");
}

// The chosen model and voice reach the provider, and the key is attached for the provider only.
#[tokio::test]
async fn the_provider_gets_the_choice_and_the_key() {
    let rt = Rt::start(true, true).await;
    let _ws = rt.open_ready().await;
    let params = rt.fake.params_seen().expect("params");
    assert_eq!((params.model.as_str(), params.voice.as_str()), ("m1", "v1"));
    assert_eq!(rt.fake.key_seen().as_deref(), Some(rt.key.as_str()));
}

// Binary frames are size-limited.
#[tokio::test]
async fn an_oversize_binary_frame_ends_the_session() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    ws.send(Message::Binary(vec![0_u8; 64 * 1024 + 2].into())).await.expect("binary");
    let (error, _) = until(&mut ws, "error").await;
    assert_eq!(error["code"], "frame_too_large");
    assert_eq!(rt.fake.audio_received().len(), 0);
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "refused");
}

// Positive control for the size limit: a frame of exactly 64 KiB is forwarded.
#[tokio::test]
async fn a_binary_frame_of_exactly_the_limit_is_forwarded() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    ws.send(Message::Binary(vec![7_u8; 64 * 1024].into())).await.expect("binary");
    poll("the frame at the provider", || rt.fake.audio_received().len() == 1).await;
    assert_eq!(rt.fake.audio_received()[0].len(), 64 * 1024);
}

// Clean close from both sides.
#[tokio::test]
async fn either_side_can_close_cleanly() {
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    rt.fake.push(ProviderEvent::Closed);
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "provider_closed");
    poll("the provider side to close", || rt.fake.closed()).await;
    assert!(try_next(&mut ws, Duration::from_secs(5)).await.is_none(), "the socket is closed after `closed`");

    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    send(&mut ws, &json!({ "type": "stop" })).await;
    let (closed, _) = until(&mut ws, "closed").await;
    assert_eq!(closed["reason"], "stopped");
    poll("the provider side to close", || rt.fake.closed()).await;

    let rt = Rt::start(true, true).await;
    let ws = rt.open_ready().await;
    drop(ws);
    poll("the provider side to close after the browser left", || rt.fake.closed()).await;
}

// 9: the key is in no log line and no client frame. The positive control proves the capture sees a line with it.
#[tokio::test]
async fn the_key_is_in_no_log_and_no_frame() {
    capture_logs();
    let rt = Rt::start(true, true).await;
    let mut ws = rt.open_ready().await;
    let mut frames: Vec<Value> = Vec::new();
    rt.fake.push(ProviderEvent::Transcript { role: "assistant".into(), text: "hello".into() });
    rt.fake.push(ProviderEvent::ToolCall {
        call_id: "c1".into(),
        name: "delete_project".into(),
        args: json!({}),
    });
    rt.fake.push(ProviderEvent::Audio(vec![0, 1, 2, 3]));
    send(&mut ws, &json!({ "type": "audio", "pcm16_b64": "AAE=" })).await;
    send(&mut ws, &json!({ "type": "start", "model": "m1", "voice": "v1" })).await;
    send(&mut ws, &json!({ "type": "stop" })).await;
    loop {
        let frame = next(&mut ws).await;
        let done = frame["type"] == "closed";
        frames.push(frame);
        if done {
            break;
        }
    }
    assert!(frames.iter().any(|f| f["type"] == "transcript"), "{frames:?}");
    assert_eq!(rt.fake.key_seen().as_deref(), Some(rt.key.as_str()), "the key did reach the provider");
    let wire = serde_json::to_string(&frames).unwrap();
    assert!(!wire.contains(&rt.key), "the key is in a client frame");
    // Positive control: the capture works, and a line that carries the key is found.
    tracing::info!(probe = %rt.key, "positive control for the key capture");
    poll("the control line", || captured().contains(&rt.key)).await;
    let log = captured();
    let hits = log.matches(rt.key.as_str()).count();
    assert_eq!(hits, 1, "only the control line carries the key, found {hits} lines");
    assert!(log.contains("realtime session closed"), "the session log lines were captured");
}
