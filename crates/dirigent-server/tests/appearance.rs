//! Acceptance tests of PFL7: the appearance routes (`GET` and `PUT /api/v1/appearance`).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::CSRF_HEADER;
use serde_json::{Value, json};
use support::{Client, TestServer};

const APPEARANCE: &str = "/api/v1/appearance";

/// PUT with the CSRF header and a JSON body; returns the status and the parsed body.
async fn put_json(client: &Client, path: &str, body: &Value) -> (u16, Value) {
    let resp = client
        .http
        .put(format!("{}{path}", client.base))
        .header(CSRF_HEADER, &client.csrf)
        .json(body)
        .send()
        .await
        .expect("put");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// GET a path; returns the status and the parsed body.
async fn get_json(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("get");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

// Acceptance 1: a valid patch is accepted, and `GET` returns the same values.
#[tokio::test]
async fn valid_patch_is_stored_and_read_back() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = put_json(&client, APPEARANCE, &json!({ "theme": "dark", "locale": "ar" })).await;
    assert_eq!(status, 200, "{body}");
    let (status, got) = get_json(&client, APPEARANCE).await;
    assert_eq!(status, 200);
    assert_eq!(got["theme"], "dark");
    assert_eq!(got["locale"], "ar");
}

// Acceptance 2: an unknown theme is refused; the message names `theme` and does not echo the value.
#[tokio::test]
async fn unknown_theme_is_400_and_names_the_field() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = put_json(&client, APPEARANCE, &json!({ "theme": "neon-pink-typo" })).await;
    assert_eq!(status, 400);
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("theme"), "{body}");
    assert!(!body.to_string().contains("neon-pink-typo"), "{body}");
}

// Acceptance 3: an out-of-range number is refused and the message names `text_percent`.
#[tokio::test]
async fn out_of_range_text_percent_is_400() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = put_json(&client, APPEARANCE, &json!({ "text_percent": 200 })).await;
    assert_eq!(status, 400);
    assert!(body["message"].as_str().unwrap_or_default().contains("text_percent"), "{body}");
}
