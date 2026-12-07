//! Route tests of the capabilities service (P4 PB16): the snapshot, the `kinds` filter, the forced probe and the CSRF
//! check, through the real HTTP stack. The inventory comes from a fixture source; no agent process runs.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::sync::Arc;

use dirigent_drivers::capabilities::CapabilityError;
use dirigent_server::capabilities_registry::CapabilityRegistry;
use dirigent_types::{Capability, CapabilityKind};
use serde_json::Value;
use support::capabilities::FixtureSource;
use support::{Client, TestOptions, TestServer};

/// A synthetic capability of `kind`.
fn item(kind: CapabilityKind, name: &str) -> Capability {
    Capability {
        kind,
        name: name.to_owned(),
        version: Some("1.0.0".to_owned()),
        source: "fixture".to_owned(),
        enabled: true,
    }
}

/// A server whose `hermes` agent answers `result` for every listing.
async fn server_with(result: Result<Vec<Capability>, CapabilityError>) -> TestServer {
    let mut registry = CapabilityRegistry::default();
    registry.insert("hermes", Arc::new(FixtureSource { result }));
    let options = TestOptions { capabilities: Some(registry), ..TestOptions::default() };
    TestServer::start_with(options).await
}

/// Sends a `GET` and returns the status and the parsed body.
async fn get(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("get");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// Three skills and one MCP server, as the fixture inventory of tests 1 and 6.
fn skills_and_mcp() -> Vec<Capability> {
    vec![
        item(CapabilityKind::Skill, "alpha"),
        item(CapabilityKind::Skill, "beta"),
        item(CapabilityKind::Skill, "gamma"),
        item(CapabilityKind::McpServer, "files"),
    ]
}

#[tokio::test]
async fn kinds_filter_returns_only_the_requested_rows() {
    // Test 1: fixture with 3 skills and 1 MCP server; `kinds=skill` gives 200 and 3 rows.
    let server = server_with(Ok(skills_and_mcp())).await;
    let client = Client::pair(&server).await;
    let (status, body) = get(&client, "/api/v1/capabilities/hermes?kinds=skill").await;
    assert_eq!(status, 200, "body: {body}");
    let items = body["inventory"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 3, "rows: {items:?}");
    assert!(items.iter().all(|row| row["kind"] == "skill"));
}

#[tokio::test]
async fn unknown_agent_is_not_found() {
    // Test 2: an agent that is not configured answers 404.
    let server = server_with(Ok(skills_and_mcp())).await;
    let client = Client::pair(&server).await;
    let (status, _) = get(&client, "/api/v1/capabilities/nobody").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn refresh_without_csrf_is_forbidden() {
    // Test 3: a `POST refresh` without the CSRF header answers 403 (the session cookie alone is not enough).
    let server = server_with(Ok(skills_and_mcp())).await;
    let client = Client::pair(&server).await;
    let resp = client
        .http
        .post(format!("{}/api/v1/capabilities/hermes/refresh", client.base))
        .json(&serde_json::json!({}))
        .send()
        .await
        .expect("post");
    assert_eq!(resp.status().as_u16(), 403);
}

#[tokio::test]
async fn refresh_with_csrf_returns_the_new_snapshot() {
    // The forced probe answers 200 with the snapshot when the CSRF header is right.
    let server = server_with(Ok(skills_and_mcp())).await;
    let client = Client::pair(&server).await;
    let resp = client
        .http
        .post(format!("{}/api/v1/capabilities/hermes/refresh", client.base))
        .header(dirigent_protocol::CSRF_HEADER, &client.csrf)
        .json(&serde_json::json!({}))
        .send()
        .await
        .expect("post");
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.expect("json");
    assert_eq!(body["inventory"]["items"].as_array().map(Vec::len), Some(4));
}

#[tokio::test]
async fn unknown_kind_is_a_typed_bad_request() {
    // A `kinds` value that is not a capability kind answers 400 with the stable code, not a silent empty list.
    let server = server_with(Ok(skills_and_mcp())).await;
    let client = Client::pair(&server).await;
    let (status, body) = get(&client, "/api/v1/capabilities/hermes?kinds=wizard").await;
    assert_eq!(status, 400);
    assert_eq!(body["code"], "unknown_kind");
}

#[tokio::test]
async fn failed_listing_returns_the_kind_and_cut_stderr_only() {
    // Errors carry the kind and the stderr cut to 500 characters; no command line or environment is sent.
    let long = "x".repeat(900);
    let server = server_with(Err(CapabilityError::Failed { code: Some(2), stderr: long })).await;
    let client = Client::pair(&server).await;
    let (status, body) = get(&client, "/api/v1/capabilities/hermes").await;
    assert_eq!(status, 502);
    assert_eq!(body["code"], "failed");
    let stderr = body["stderr"].as_str().expect("stderr");
    assert_eq!(stderr.chars().count(), 500);
    assert!(!body.to_string().contains("exit"), "no command detail in the body: {body}");
}
