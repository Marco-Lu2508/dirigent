//! P5 PFM1 acceptance tests 2, 3, 4 and 6: the desktop routes, the sandbox gate and the frame rate on the hub.
//! A fake `Xvfb` script and a solid-colour frame source stand in for the X server.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_desktop::Gate;
use dirigent_protocol::routes::{DESKTOP_START, DESKTOP_STATUS, DESKTOP_STOP};
use dirigent_server::hub::Envelope;
use dirigent_server::routes::desktop::DesktopSeams;
use dirigent_types::{DesktopEvent, GlobalEvent};
use serde_json::{Value, json};
use support::fake_xvfb::{FakeXvfb, alive, solid_factory};
use support::{Client, TestOptions, TestServer};

/// A gate with the given `DIRIGENT_SANDBOX` value and `/.dockerenv` answer.
fn gate(env: Option<&'static str>, dockerenv: bool) -> Gate {
    Gate::new(Arc::new(move |_| env.map(str::to_owned)), Arc::new(move |_| dockerenv))
}

/// A server with the fake display, the gate and the desktop settings.
async fn server(fake: &FakeXvfb, gate: Gate, enabled: bool, fps: u8) -> TestServer {
    let desktop = DesktopSeams {
        gate: Some(gate),
        config: Some(fake.config.clone()),
        factory: Some(solid_factory()),
        ..Default::default()
    };
    let settings = json!({ "desktop": { "enabled": enabled, "fps": fps } });
    TestServer::start_with(TestOptions { settings: Some(settings), desktop, ..TestOptions::default() }).await
}

async fn get(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.unwrap();
    (resp.status().as_u16(), resp.json().await.unwrap_or(Value::Null))
}

/// Test 2: outside the sandbox, start answers 409 `not_sandboxed` and nothing was spawned: the fake never ran, and
/// no process of this test's own script path exists. (A global `pgrep -f Xvfb` would see the fakes of the parallel tests.)
#[tokio::test]
async fn start_outside_the_sandbox_is_refused_and_spawns_nothing() {
    let fake = FakeXvfb::new();
    let server = server(&fake, gate(None, true), true, 5).await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!((status, &body["code"]), (409, &json!("not_sandboxed")), "{body}");
    assert!(!fake.started().exists(), "the display program must not run");
    assert!(!fake.config.socket_dir.exists(), "no directory is touched before the gate");
    let script = fake.config.xvfb_program.clone();
    let out = std::process::Command::new("pgrep").args(["-f", &script]).output().unwrap();
    assert_eq!(out.stdout.len(), 0, "a process of the fake exists");
    let text = body.to_string();
    assert!(!text.contains(&script) && !text.contains("/tmp"), "{text}");
    let (_, st) = get(&client, DESKTOP_STATUS).await;
    assert_eq!((st["sandboxed"].as_bool(), st["running"].as_bool()), (Some(false), Some(false)), "{st}");
}

/// Test 3: sandboxed but switched off in the settings, start answers 409 `disabled`.
#[tokio::test]
async fn start_with_the_setting_off_is_refused() {
    let fake = FakeXvfb::new();
    let server = server(&fake, gate(Some("1"), true), false, 5).await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!((status, &body["code"]), (409, &json!("disabled")), "{body}");
    assert!(!fake.started().exists());
    let (_, st) = get(&client, DESKTOP_STATUS).await;
    assert_eq!((st["enabled"].as_bool(), st["sandboxed"].as_bool()), (Some(false), Some(true)), "{st}");
}

/// Test 4: enabled and sandboxed: start runs the fake with `-nolisten tcp`, status agrees, stop removes the lock
/// file and the process.
#[tokio::test]
async fn start_status_stop_with_the_fake_display() {
    let fake = FakeXvfb::new();
    let server = server(&fake, gate(Some("1"), true), true, 5).await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["running"], json!(true));
    let (_, st) = get(&client, DESKTOP_STATUS).await;
    assert_eq!(
        (st["width"].as_u64(), st["height"].as_u64(), st["running"].as_bool()),
        (Some(320), Some(240), Some(true))
    );
    let args = std::fs::read_to_string(fake.started()).unwrap();
    assert!(args.contains("-nolisten tcp") && args.contains("320x240x24"), "{args}");
    assert_eq!(fake.locks().len(), 1);
    let pid = fake.pid().expect("pid");
    let (again, _) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!(again, 409, "a second start is refused");
    let (status, _) = client.post_json(DESKTOP_STOP, &json!({})).await;
    assert_eq!(status, 204);
    assert_eq!(fake.locks().len(), 0, "the lock file is gone");
    assert!(!alive(pid), "the display process is gone");
    let (_, st) = get(&client, DESKTOP_STATUS).await;
    assert_eq!(st["running"], json!(false));
}

/// Test 6: with `fps: 5` the hub gets 4 to 6 frames in one second, and a frame in the replay ring has no picture.
#[tokio::test]
async fn frames_arrive_at_the_configured_rate() {
    let fake = FakeXvfb::new();
    let server = server(&fake, gate(Some("1"), true), true, 5).await;
    let client = Client::pair(&server).await;
    let mut sub = server.hub.subscribe(None);
    let (status, body) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!(status, 200, "{body}");
    let mut seqs = Vec::new();
    let first = loop {
        let (hub_seq, envelope) =
            tokio::time::timeout(Duration::from_secs(5), sub.live.recv()).await.unwrap().unwrap();
        if let Envelope::Global(GlobalEvent::Desktop(DesktopEvent::Frame { seq, jpeg_b64, .. })) = envelope {
            assert_ne!(jpeg_b64, "");
            seqs.push((hub_seq, seq));
            break Instant::now();
        }
    };
    while first.elapsed() < Duration::from_secs(1) {
        let left = Duration::from_secs(1).saturating_sub(first.elapsed());
        if let Ok(Ok((hub_seq, Envelope::Global(GlobalEvent::Desktop(DesktopEvent::Frame { seq, .. }))))) =
            tokio::time::timeout(left, sub.live.recv()).await
        {
            seqs.push((hub_seq, seq));
        }
    }
    let count = seqs.len();
    assert!((4..=6).contains(&count), "frames in one second: {count}");
    let replay = server.hub.replay_since(seqs[0].0 - 1).unwrap();
    let held = replay.iter().any(|(_, e)| matches!(e, Envelope::Global(GlobalEvent::Desktop(DesktopEvent::Frame { jpeg_b64, .. })) if !jpeg_b64.is_empty()));
    assert!(!held, "the ring must not hold pictures");
    client.post_json(DESKTOP_STOP, &json!({})).await;
}
