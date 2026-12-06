//! Acceptance tests of PI11: the session guard on the forge routes, and the status of the route that PI14 implements.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::routes;
use serde_json::json;
use support::TestServer;

/// Test 4: every forge route without a session answers 401 before any handler runs.
#[tokio::test]
async fn t4_forge_routes_without_session_are_unauthorized() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    for path in [
        routes::FORGE_ADD,
        routes::FORGE_REMOVE,
        routes::FORGE_TOKEN_SET,
        routes::FORGE_ISSUES,
        routes::FORGE_PULLS,
        routes::FORGE_CHECKS,
        routes::FORGE_MERGE,
        routes::FORGE_TO_TASK,
    ] {
        let resp = http.post(server.url(path)).json(&json!({})).send().await.unwrap();
        assert_eq!(resp.status(), 401, "{path} without a session must be 401");
    }
    let resp = http.get(server.url(routes::FORGE_LIST)).send().await.unwrap();
    assert_eq!(resp.status(), 401, "list without a session must be 401");
}

/// Test 4 (second half): FORGE_TO_TASK answers 501 until PI14 implements it.
#[tokio::test]
async fn t4_to_task_is_not_implemented_yet() {
    let server = TestServer::start().await;
    let client = support::Client::pair(&server).await;
    let (status, _) = client.post_json(routes::FORGE_TO_TASK, &json!({})).await;
    assert_eq!(status, 501);
}
