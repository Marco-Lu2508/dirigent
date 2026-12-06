//! CX8 acceptance tests: quick message routes (`/api/v1/quick-messages`).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::routes;
use dirigent_types::QuickMessage;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// Lists the quick messages over GET and returns the array.
async fn list(client: &Client) -> Vec<Value> {
    let (status, bytes) = client.get_bytes(routes::QUICK_MESSAGES).await;
    assert_eq!(status, 200);
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    body["messages"].as_array().unwrap().clone()
}

/// Test 1: POST a draft returns 200 with a non-empty id; GET then returns one item.
#[tokio::test]
async fn create_returns_message_and_list_shows_it() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    assert_eq!(list(&client).await.len(), 0);

    let (status, body) = client
        .post_json(
            routes::QUICK_MESSAGE_CREATE,
            &json!({ "title": "Standup", "body": "Yesterday", "shortcut": "standup" }),
        )
        .await;
    assert_eq!(status, 200);
    let created: QuickMessage = serde_json::from_value(body).unwrap();
    assert_ne!(created.id.as_str(), "");
    assert_eq!(created.shortcut.as_deref(), Some("standup"));

    let items = list(&client).await;
    assert_eq!(items.len(), 1);
}

/// Test 2: a second draft with the same shortcut gives 400 naming the shortcut; the list still has one item.
#[tokio::test]
async fn duplicate_shortcut_is_bad_request_and_store_unchanged() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let first = json!({ "title": "Standup", "body": "Yesterday", "shortcut": "standup" });
    let (status, _) = client.post_json(routes::QUICK_MESSAGE_CREATE, &first).await;
    assert_eq!(status, 200);

    let second = json!({ "title": "Other", "body": "Text", "shortcut": "standup" });
    let (status, body) = client.post_json(routes::QUICK_MESSAGE_CREATE, &second).await;
    assert_eq!(status, 400);
    assert!(body["message"].as_str().unwrap().contains("standup"), "body: {body}");
    assert_eq!(list(&client).await.len(), 1);
}

/// Test 3: PATCH with `{"shortcut": null}` clears the shortcut and moves `updated_at_ms` forward.
#[tokio::test]
async fn patch_clears_shortcut_and_advances_updated_at() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, body) = client
        .post_json(
            routes::QUICK_MESSAGE_CREATE,
            &json!({ "title": "Standup", "body": "Yesterday", "shortcut": "standup" }),
        )
        .await;
    let before: QuickMessage = serde_json::from_value(body).unwrap();
    let url = client.base.clone() + &routes::QUICK_MESSAGE_UPDATE.replace("{id}", before.id.as_str());

    let resp = client
        .http
        .patch(&url)
        .header(CSRF_HEADER, &client.csrf)
        .json(&json!({ "shortcut": null }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let after: QuickMessage = resp.json().await.unwrap();
    assert_eq!(after.shortcut, None);
    assert!(after.updated_at_ms > before.updated_at_ms);
}

/// Test 4: DELETE returns 204; GET then returns an empty list.
#[tokio::test]
async fn delete_returns_no_content_and_list_is_empty() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, body) = client
        .post_json(routes::QUICK_MESSAGE_CREATE, &json!({ "title": "Standup", "body": "Yesterday" }))
        .await;
    let created: QuickMessage = serde_json::from_value(body).unwrap();
    let url = client.base.clone() + &routes::QUICK_MESSAGE_DELETE.replace("{id}", created.id.as_str());

    let resp = client.http.delete(&url).header(CSRF_HEADER, &client.csrf).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 204);
    assert_eq!(list(&client).await.len(), 0);
}

/// Test 5: POST without a session cookie gives 401 and the store stays unchanged.
#[tokio::test]
async fn post_without_session_is_unauthorized_and_store_unchanged() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    let resp = http
        .post(server.url(routes::QUICK_MESSAGE_CREATE))
        .header(CSRF_HEADER, "anything")
        .json(&json!({ "title": "Standup", "body": "Yesterday" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 401);
    assert_eq!(server.app.store.list_quick_messages().unwrap().len(), 0);
}

/// Test 6: POST with a session but without the CSRF header gives 403.
#[tokio::test]
async fn post_without_csrf_token_is_forbidden() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let resp = client
        .http
        .post(server.url(routes::QUICK_MESSAGE_CREATE))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(json!({ "title": "Standup", "body": "Yesterday" }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);
    assert_eq!(server.app.store.list_quick_messages().unwrap().len(), 0);
}
