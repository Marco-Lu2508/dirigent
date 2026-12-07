//! P5 PFM2 acceptance test 3: `POST /api/v1/desktop/input` without a running desktop answers 409 `not_running`.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use dirigent_protocol::routes::DESKTOP_INPUT;
use serde_json::json;
use support::{Client, TestServer};

/// Test 3: no desktop runs, so a valid input event is refused with 409 and the stable code.
#[tokio::test]
async fn input_without_a_running_desktop_is_refused() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(DESKTOP_INPUT, &json!({ "kind": "move", "x": 10, "y": 20 })).await;
    assert_eq!((status, &body["code"]), (409, &json!("not_running")), "{body}");
}
