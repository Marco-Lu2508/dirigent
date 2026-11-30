//! Highlight endpoint: the session guard applies, and code comes back escaped through the real router.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use dirigent_protocol::routes;
use serde_json::json;
use support::{Client, TestServer};

#[tokio::test]
async fn highlight_requires_a_session() {
    let server = TestServer::start().await;
    let http = reqwest::Client::new();
    let resp = http
        .post(server.url(routes::HIGHLIGHT))
        .json(&json!({ "code": "let x = 1;", "language": "rust" }))
        .send()
        .await
        .expect("request");
    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn highlight_escapes_script_tags_in_code() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let code = "// <script>alert(1)</script>\nlet s = \"<img src=x onerror=y>\";\n";
    let (status, body) =
        client.post_json(routes::HIGHLIGHT, &json!({ "code": code, "language": "rust" })).await;
    assert_eq!(status, 200);
    let html = body["html"].as_str().expect("html");
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("<img"), "{html}");
    assert!(html.contains("&lt;script&gt;"), "{html}");
    assert!(html.contains("class=\""), "{html}");
}

#[tokio::test]
async fn unknown_language_comes_back_escaped() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) =
        client.post_json(routes::HIGHLIGHT, &json!({ "code": "a < b", "language": "nope" })).await;
    assert_eq!(status, 200);
    assert_eq!(body["html"], "a &lt; b");
}
