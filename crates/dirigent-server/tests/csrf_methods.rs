//! CSRF on every state-changing method (security fix: the guard used to check the token on `POST` only, so a forged
//! cross-site `PUT`, `PATCH` or `DELETE` with the session cookie went through).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::{CSRF_HEADER, routes};
use reqwest::Method;
use serde_json::json;
use support::{Client, TestServer};

/// Sends `method` to `path` with a JSON body, with or without the CSRF header; returns the status.
async fn send(client: &Client, method: Method, path: &str, csrf: Option<&str>) -> u16 {
    let mut request = client.http.request(method, format!("{}{path}", client.base)).json(&json!({}));
    if let Some(token) = csrf {
        request = request.header(CSRF_HEADER, token);
    }
    request.send().await.expect("request").status().as_u16()
}

/// Routes that answer to one state-changing method each, with the method (taken from the route registration).
fn state_changing_routes() -> Vec<(Method, String)> {
    vec![
        (Method::PUT, routes::APPEARANCE.to_owned()),
        (Method::PUT, routes::PERSONAL.to_owned()),
        (Method::DELETE, routes::LOG_CLEAR.to_owned()),
        (Method::DELETE, routes::CUSTOM_CSS_ITEM.replace("{id}", "x")),
        (Method::PATCH, routes::CANVAS_ITEM.replace("{board}", "b").replace("{item}", "1")),
    ]
}

/// A state-changing request without the CSRF token is refused with 403 for PUT, PATCH and DELETE, like POST.
#[tokio::test]
async fn put_patch_and_delete_without_a_token_are_403() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    for (method, path) in state_changing_routes() {
        let status = send(&client, method.clone(), &path, None).await;
        assert_eq!(status, 403, "{method} {path} must need the CSRF token");
    }
}

/// A wrong token is refused too, and the right token gets past the guard (any status but 403).
#[tokio::test]
async fn wrong_token_is_403_and_the_right_token_passes_the_guard() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    for (method, path) in state_changing_routes() {
        let wrong = send(&client, method.clone(), &path, Some("not-the-token")).await;
        assert_eq!(wrong, 403, "{method} {path} with a wrong token");
        let right = send(&client, method.clone(), &path, Some(&client.csrf)).await;
        assert_ne!(right, 403, "{method} {path} with the right token must reach the handler");
        assert_ne!(right, 401, "{method} {path}: the session is paired");
    }
}

/// Safe methods need no token.
#[tokio::test]
async fn get_needs_no_token() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let status = client.http.get(format!("{}{}", client.base, routes::APPEARANCE)).send().await.expect("get");
    assert_eq!(status.status().as_u16(), 200);
}

/// The method list above covers every state-changing method the router registers besides POST: a new `.put(`,
/// `.patch(` or `.delete(` registration must be added to the test (the guard protects it either way).
#[test]
fn guard_treats_every_non_safe_method_as_state_changing() {
    let source = include_str!("../src/guard.rs");
    assert!(source.contains("fn changes_state"), "the guard must decide by method, not by POST only");
    assert!(!source.contains("*req.method() == Method::POST"), "POST-only check is back");
}
