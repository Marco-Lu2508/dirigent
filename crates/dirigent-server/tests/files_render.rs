//! ROUTES2 item A: the Markdown and highlight POST routes, through the real HTTP stack.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_protocol::routes;
use serde_json::{Value, json};
use support::{Client, TestOptions, TestServer};

/// Starts a server with `root` as the only project root, adds it as a project, and returns the project identifier.
async fn start(root: &Path) -> (TestServer, Client, String) {
    let canonical = fs::canonicalize(root).unwrap().display().to_string();
    let options = TestOptions {
        settings: Some(json!({ "general": { "project_roots": [canonical] } })),
        ..TestOptions::default()
    };
    let server = TestServer::start_with(options).await;
    let client = Client::pair(&server).await;
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": root.display().to_string() })).await;
    assert_eq!(status, 200, "adding the project: {body}");
    let id = body["id"].as_str().unwrap().to_owned();
    (server, client, id)
}

/// A project folder under a temporary directory, and a sibling folder outside it holding a secret.
fn project() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("sub")).unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "# OUTSIDE-SECRET\n").unwrap();
    (tmp, root)
}

/// POST of the Markdown route with the CSRF header; returns the status and the parsed body.
async fn markdown(client: &Client, id: &str, path: &str) -> (u16, Value) {
    client.post_json(routes::FILES_MARKDOWN, &json!({ "root": id, "path": path })).await
}

/// POST of the highlight route with the CSRF header; returns the status and the parsed body.
async fn highlight(client: &Client, id: &str, path: &str, from: u32, to: u32) -> (u16, Value) {
    client
        .post_json(
            routes::FILES_HIGHLIGHT,
            &json!({ "root": id, "path": path, "from_line": from, "to_line": to }),
        )
        .await
}

/// The sanitiser drops raw HTML, event attributes and `javascript:` links from the Markdown source.
#[tokio::test]
async fn markdown_response_has_no_script_handler_or_javascript_link() {
    let (_tmp, root) = project();
    let source = "# Title\n\n<script>alert(1)</script>\n\n<img src=x onerror=alert(2)>\n\n\
                  [click](javascript:alert(3))\n\n[ok](https://example.com/a)\n";
    fs::write(root.join("doc.md"), source).unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, body) = markdown(&client, &id, "doc.md").await;
    assert_eq!(status, 200, "{body}");
    let html = body["html"].as_str().unwrap();
    assert!(html.contains("<h1"), "the heading is rendered: {html}");
    assert!(html.contains("https://example.com/a"), "a safe link is kept: {html}");
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("onerror"), "{html}");
    assert!(!html.contains("javascript:"), "{html}");
}

/// `../` is refused with the same 400 `InvalidPath` as the preview route, and the error body names no path.
#[tokio::test]
async fn markdown_path_escape_is_refused_like_the_preview_route() {
    let (_tmp, root) = project();
    let (_server, client, id) = start(&root).await;
    let (status, body) = markdown(&client, &id, "../outside/secret.md").await;
    assert_eq!(status, 400, "{body}");
    let text = body.to_string();
    assert!(!text.contains("outside") && !text.contains("secret"), "{text}");
    let url = format!("{}{}?root={id}&path=..%2Foutside%2Fsecret.md", client.base, routes::FILES_PREVIEW);
    let resp = client.http.get(url).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 400, "the preview route refuses the same path");
}

/// A POST without the CSRF header is refused with 403 before the handler runs.
#[tokio::test]
async fn markdown_and_highlight_require_the_csrf_header() {
    let (_tmp, root) = project();
    fs::write(root.join("a.md"), "# A\n").unwrap();
    let (_server, client, id) = start(&root).await;
    for route in [routes::FILES_MARKDOWN, routes::FILES_HIGHLIGHT] {
        let body = json!({ "root": id, "path": "a.md", "from_line": 0, "to_line": 1 });
        let resp = client.http.post(format!("{}{route}", client.base)).json(&body).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 403, "{route}");
    }
}

/// Without a session cookie both routes answer 401.
#[tokio::test]
async fn markdown_and_highlight_require_a_session() {
    let (_tmp, root) = project();
    fs::write(root.join("a.md"), "# A\n").unwrap();
    let (server, _client, _id) = start(&root).await;
    let http = reqwest::Client::new();
    for route in [routes::FILES_MARKDOWN, routes::FILES_HIGHLIGHT] {
        let body = json!({ "root": "x", "path": "a.md", "from_line": 0, "to_line": 1 });
        let resp = http.post(server.url(route)).json(&body).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 401, "{route}");
    }
}

/// The highlight route returns spans for the requested lines of a Rust file.
#[tokio::test]
async fn highlight_returns_spans_for_the_requested_lines() {
    let (_tmp, root) = project();
    fs::write(root.join("sub/lib.rs"), "fn main() {\n    let x = 1;\n}\n").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, body) = highlight(&client, &id, "sub/lib.rs", 0, 2).await;
    assert_eq!(status, 200, "{body}");
    let spans = body["spans"].as_array().unwrap();
    assert!(!spans.is_empty(), "a Rust line has coloured spans");
    for span in spans {
        let line = span["line"].as_u64().unwrap();
        assert!(line < 2, "span outside the requested lines: {span}");
    }
    let (status, body) = highlight(&client, &id, "sub/lib.rs", 1, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["spans"].as_array().unwrap().len(), 0, "an empty range has no spans");
}

/// A range with `from_line > to_line`, or with more than 2,000 lines, is refused with 400; 2,000 lines is allowed.
#[tokio::test]
async fn highlight_range_is_ordered_and_bounded() {
    let (_tmp, root) = project();
    fs::write(root.join("a.rs"), "fn a() {}\n").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, _) = highlight(&client, &id, "a.rs", 5, 4).await;
    assert_eq!(status, 400, "from_line > to_line");
    let (status, _) = highlight(&client, &id, "a.rs", 0, 2001).await;
    assert_eq!(status, 400, "2001 lines");
    let (status, body) = highlight(&client, &id, "a.rs", 0, 2000).await;
    assert_eq!(status, 200, "{body}");
}

/// A binary file is refused with 415 on the highlight route, and `../` with 400.
#[tokio::test]
async fn highlight_refuses_binary_and_path_escape() {
    let (_tmp, root) = project();
    fs::write(root.join("blob.bin"), [0u8, 1, 2, 0, 255, 0]).unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, body) = highlight(&client, &id, "blob.bin", 0, 1).await;
    assert_eq!(status, 415, "{body}");
    let (status, body) = highlight(&client, &id, "../outside/secret.md", 0, 1).await;
    assert_eq!(status, 400, "{body}");
    assert!(!body.to_string().contains("outside"), "{body}");
}
