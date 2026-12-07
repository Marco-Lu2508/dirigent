//! ROUTES2 item B: `VOICE_LOCAL_MODEL`. GET reports the local model (no path); POST answers 422 `unsupported`
//! because no pinned download entry is registered.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;

use dirigent_protocol::routes::VOICE_LOCAL_MODEL;
use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// GET of the local-model route with the session cookie.
async fn get_status(client: &Client) -> (u16, Value) {
    let resp = client.http.get(format!("{}{VOICE_LOCAL_MODEL}", client.base)).send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// With no model file, GET says `present: false` and carries no size and no path.
#[tokio::test]
async fn get_reports_a_missing_model_without_a_path() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = get_status(&client).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({ "present": false }), "no size and no path when absent");
    assert!(!body.to_string().contains(server.data_dir.to_str().unwrap()), "{body}");
}

/// With the model file on disk, GET reports `present: true` and its size; the data directory is never named.
#[tokio::test]
async fn get_reports_a_present_model_with_its_size_and_no_path() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let dir = server.data_dir.join("voice-models");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ggml-base.en.bin"), b"0123456789").unwrap();
    let (status, body) = get_status(&client).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["present"], json!(true));
    assert_eq!(body["size_bytes"], json!(10));
    let text = body.to_string();
    assert!(!text.contains("path") && !text.contains("voice-models"), "{text}");
    assert!(!text.contains(server.data_dir.to_str().unwrap()), "{text}");
}

/// POST answers 422 `unsupported` with a message that names the missing download entry, and nothing is downloaded.
#[tokio::test]
async fn post_is_unsupported_until_a_download_entry_exists() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(VOICE_LOCAL_MODEL, &json!({ "download": true })).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(body["code"], json!("unsupported"));
    assert!(body["message"].as_str().unwrap().contains("no download entry"), "{body}");
    let (status, _) = get_status(&client).await;
    assert_eq!(status, 200);
    let dir = server.data_dir.join("voice-models");
    assert!(!dir.exists(), "POST must not create the model directory");
}

/// The POST route needs the CSRF header like every other POST.
#[tokio::test]
async fn post_without_csrf_is_forbidden() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let resp = client
        .http
        .post(format!("{}{VOICE_LOCAL_MODEL}", client.base))
        .header(CONTENT_TYPE, "application/json")
        .body("{\"download\":true}")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);
}
