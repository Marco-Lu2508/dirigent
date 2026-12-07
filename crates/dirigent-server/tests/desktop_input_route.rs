//! P5 PFM2 acceptance test 3: `POST /api/v1/desktop/input` without a running desktop answers 409 `not_running`.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::sync::{Arc, Mutex};

use dirigent_desktop::input::{InputError, XTestSink};
use dirigent_desktop::{Gate, InputFactory};
use dirigent_protocol::routes::{DESKTOP_INPUT, DESKTOP_START, DESKTOP_STOP};
use dirigent_server::routes::desktop::DesktopSeams;
use serde_json::json;
use support::fake_xvfb::{FakeXvfb, solid_factory};
use support::{Client, TestOptions, TestServer};

/// A sink that writes each XTEST call into a shared log.
struct Rec(Arc<Mutex<Vec<String>>>);

impl XTestSink for Rec {
    fn fake_key(&mut self, keycode: u8, down: bool) -> Result<(), InputError> {
        self.0.lock().unwrap().push(format!("key {keycode} {down}"));
        Ok(())
    }
    fn fake_motion(&mut self, x: i16, y: i16) -> Result<(), InputError> {
        self.0.lock().unwrap().push(format!("motion {x} {y}"));
        Ok(())
    }
    fn fake_button(&mut self, button: u8, down: bool) -> Result<(), InputError> {
        self.0.lock().unwrap().push(format!("button {button} {down}"));
        Ok(())
    }
}

/// A server whose desktop starts in the fake display and whose input opens `input`.
async fn running_server(fake: &FakeXvfb, input: InputFactory) -> TestServer {
    let gate = Gate::new(Arc::new(|_: &str| Some("1".to_owned())), Arc::new(|_: &std::path::Path| true));
    let desktop = DesktopSeams {
        gate: Some(gate),
        config: Some(fake.config.clone()),
        factory: Some(solid_factory()),
        input: Some(input),
    };
    let settings = json!({ "desktop": { "enabled": true, "fps": 5 } });
    TestServer::start_with(TestOptions { settings: Some(settings), desktop, ..TestOptions::default() }).await
}

/// Test 3: no desktop runs, so a valid input event is refused with 409 and the stable code.
#[tokio::test]
async fn input_without_a_running_desktop_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_INPUT, &json!({ "kind": "move", "x": 10, "y": 20 })).await;
    assert_eq!((status, &body["code"]), (409, &json!("not_running")), "{body}");
}

/// With a running desktop and a sink that opens, a key and a move are sent to the sink and answer 204.
#[tokio::test]
async fn input_with_a_running_desktop_reaches_the_sink() {
    let fake = FakeXvfb::new();
    let log = Arc::new(Mutex::new(Vec::new()));
    let log2 = Arc::clone(&log);
    let input: InputFactory =
        Arc::new(move |_: &str| Ok(Box::new(Rec(Arc::clone(&log2))) as Box<dyn XTestSink + Send>));
    let server = running_server(&fake, input).await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) =
        client.post_json(DESKTOP_INPUT, &json!({ "kind": "key", "key": "a", "down": true })).await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = client.post_json(DESKTOP_INPUT, &json!({ "kind": "move", "x": 10, "y": 20 })).await;
    assert_eq!(status, 204, "{body}");
    assert_eq!(*log.lock().unwrap(), vec!["key 38 true".to_owned(), "motion 10 20".to_owned()]);
    let (status, _) = client.post_json(DESKTOP_STOP, &json!({})).await;
    assert_eq!(status, 204);
}

/// With a running desktop but no sink that opens, the answer is 501 `unsupported`: the only case of that answer.
#[tokio::test]
async fn input_is_501_only_when_no_sink_can_be_built() {
    let fake = FakeXvfb::new();
    let input: InputFactory = Arc::new(|_: &str| Err(InputError::Unsupported));
    let server = running_server(&fake, input).await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_START, &json!({ "width": 320, "height": 240 })).await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = client.post_json(DESKTOP_INPUT, &json!({ "kind": "move", "x": 1, "y": 1 })).await;
    assert_eq!((status, &body["code"]), (501, &json!("unsupported")), "{body}");
    let (status, _) = client.post_json(DESKTOP_STOP, &json!({})).await;
    assert_eq!(status, 204);
}
