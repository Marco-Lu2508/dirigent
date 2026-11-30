//! Unit tests of the embedded UI responder: cache headers, MIME types, SPA fallback and method handling.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::borrow::Cow;

use axum::http::{Method, StatusCode, Uri, header};
use dirigent_server::assets::{cache_control, is_hashed_asset, mime_for, respond};
use http_body_util::BodyExt;

fn lookup(path: &str) -> Option<Cow<'static, [u8]>> {
    let body: &'static [u8] = match path {
        "index.html" => b"<html>app</html>",
        "dirigent-ui-0123456789ab.wasm" => b"\0asm",
        "dirigent-ui-0123456789ab.js" => b"console.log(1)",
        "style.css" => b"body{}",
        _ => return None,
    };
    Some(Cow::Borrowed(body))
}

async fn get(path: &str, method: Method) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let uri: Uri = path.parse().expect("uri");
    let resp = respond(lookup, &method, &uri);
    let (parts, body) = resp.into_parts();
    let bytes = body.collect().await.expect("body").to_bytes().to_vec();
    (parts.status, parts.headers, bytes)
}

#[test]
fn hashed_asset_names_are_detected() {
    assert!(is_hashed_asset("assets/app-0123456789ab.wasm"));
    assert!(is_hashed_asset("app-deadbeef12.js"));
    assert!(is_hashed_asset("dirigent-ui-8597cc346ae2c176_bg.wasm"), "trunk's wasm name");
    assert!(!is_hashed_asset("index.html"));
    assert!(!is_hashed_asset("app-short1.js"));
    assert!(!is_hashed_asset("app-nothex-zzzzzzzz.js"));
}

#[test]
fn cache_policy_per_file_kind() {
    assert_eq!(cache_control("dirigent-ui-0123456789ab.wasm"), "public, max-age=31536000, immutable");
    assert_eq!(cache_control("index.html"), "no-cache");
    assert_eq!(cache_control("style.css"), "no-cache");
}

#[test]
fn mime_types() {
    assert_eq!(mime_for("x-0123456789.wasm"), "application/wasm");
    assert_eq!(mime_for("index.html"), "text/html");
    assert_eq!(mime_for("app.css"), "text/css");
    assert_eq!(mime_for("app.js"), "text/javascript");
}

#[tokio::test]
async fn root_serves_index_with_no_cache() {
    let (status, headers, body) = get("/", Method::GET).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    assert_eq!(headers[header::CONTENT_TYPE], "text/html");
    assert_eq!(body, b"<html>app</html>");
}

#[tokio::test]
async fn hashed_wasm_is_immutable_with_wasm_mime() {
    let (status, headers, _) = get("/dirigent-ui-0123456789ab.wasm", Method::GET).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/wasm");
    assert_eq!(headers[header::CACHE_CONTROL], "public, max-age=31536000, immutable");
}

#[tokio::test]
async fn client_route_falls_back_to_index() {
    let (status, headers, body) = get("/sessions/abc/details", Method::GET).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    assert_eq!(body, b"<html>app</html>");
}

#[tokio::test]
async fn missing_file_with_extension_is_404() {
    let (status, _, _) = get("/missing.js", Method::GET).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn api_paths_are_never_served_the_ui() {
    let (status, _, body) = get("/api/v1/nothing", Method::GET).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body, Vec::<u8>::new());
}

#[tokio::test]
async fn head_sends_headers_without_body() {
    let (status, headers, body) = get("/style.css", Method::HEAD).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "text/css");
    assert_eq!(body, Vec::<u8>::new());
}

#[tokio::test]
async fn post_is_method_not_allowed() {
    let (status, headers, _) = get("/", Method::POST).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(headers[header::ALLOW], "GET, HEAD");
}
