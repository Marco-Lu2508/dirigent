//! ROUTES1 item 2: the rollback route refuses a body without `confirm` before it touches any binary.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use dirigent_protocol::routes;
use serde_json::json;
use support::{Client, TestServer};

#[tokio::test]
async fn rollback_without_confirm_is_a_bad_request() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = client.post_json(routes::UPDATE_ROLLBACK, &json!({})).await;
    assert_eq!(status, 400, "{body}");
    let (status, _) = client.post_json(routes::UPDATE_ROLLBACK, &json!({ "confirm": false })).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn rollback_is_refused_for_an_unpaired_client() {
    let server = TestServer::start().await;
    let resp = reqwest::Client::new().post(server.url(routes::UPDATE_ROLLBACK)).send().await.unwrap();
    assert_eq!(resp.status(), 401);
}
