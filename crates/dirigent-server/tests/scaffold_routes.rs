//! ROUTES1 item 1: the scaffold routes answer on the protocol paths only, behind the session guard.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use dirigent_protocol::routes;
use support::{Client, TestServer};

#[tokio::test]
async fn scaffold_protocol_paths_are_guarded() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    let templates = http.get(server.url(routes::SCAFFOLD_TEMPLATES)).send().await.unwrap();
    assert_eq!(templates.status(), 401, "unpaired GET must be refused by the guard");
    let create = http.post(server.url(routes::SCAFFOLD_CREATE)).send().await.unwrap();
    assert_eq!(create.status(), 401, "unpaired POST must be refused by the guard");
}

#[tokio::test]
async fn old_scaffold_paths_are_not_served() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    for old in ["/api/scaffold/templates", "/api/scaffold"] {
        let resp = http.get(server.url(old)).send().await.unwrap();
        assert_eq!(resp.status(), 404, "{old} must not be served");
    }
}

#[tokio::test]
async fn paired_client_lists_the_bundled_templates() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let resp =
        client.http.get(format!("{}{}", client.base, routes::SCAFFOLD_TEMPLATES)).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert!(body.as_array().is_some_and(|items| !items.is_empty()), "{body}");
}
