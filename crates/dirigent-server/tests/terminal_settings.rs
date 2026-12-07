//! TERM17 acceptance test 3: a terminal shell with shell metacharacters is refused by the settings route with a 400, and
//! the stored value does not change. A plain absolute shell path is accepted and stored.
#![allow(clippy::expect_used, clippy::unwrap_used)]
mod support;

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// The terminal section of the stored settings, read through the settings route.
async fn stored_terminal(client: &Client) -> Value {
    let (_, settings) = client.post_json(routes::SETTINGS_GET, &json!({})).await;
    settings["terminal"].clone()
}

/// Test 3: `terminal.shell = "/bin/sh; rm"` is a 400 and the stored terminal settings are unchanged.
#[tokio::test]
async fn shell_with_metacharacters_is_refused_and_not_stored() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let before = stored_terminal(&client).await;
    let patch = json!({ "patch": { "terminal": { "shell": "/bin/sh; rm" } } });
    let (status, _) = client.post_status(routes::SETTINGS_UPDATE, &patch).await;
    assert_eq!(status.as_u16(), 400);
    assert_eq!(stored_terminal(&client).await, before);
}

/// A plain absolute shell path passes the same check and is stored.
#[tokio::test]
async fn plain_absolute_shell_is_accepted_and_stored() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let patch = json!({ "patch": { "terminal": { "shell": "/bin/sh" } } });
    let (status, _) = client.post_status(routes::SETTINGS_UPDATE, &patch).await;
    assert_eq!(status.as_u16(), 200);
    assert_eq!(stored_terminal(&client).await["shell"], json!("/bin/sh"));
}
