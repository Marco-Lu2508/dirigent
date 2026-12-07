//! ED15 acceptance tests: the preview and download GET handlers, through the real HTTP stack and its headers.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use dirigent_protocol::routes;
use reqwest::header::HeaderMap;
use serde_json::json;
use support::{Client, TestOptions, TestServer};

/// Synthetic PNG: the signature and filler bytes.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic";

/// Starts a server with `root` as the only project root and adds it as a project; returns the project identifier.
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

/// A fresh project folder under a temporary directory, and a sibling folder outside it holding a secret.
fn project() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("proj");
    fs::create_dir_all(root.join("sub")).unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "OUTSIDE-SECRET\n").unwrap();
    (tmp, root)
}

/// Percent-encodes every byte outside the unreserved set, so a query value survives as written.
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// GET `route?root=&path=` with the session cookie; returns the status, the headers and the body bytes.
async fn get(client: &Client, route: &str, id: &str, path: &str) -> (u16, HeaderMap, Vec<u8>) {
    let url = format!("{}{route}?root={}&path={}", client.base, enc(id), enc(path));
    get_url(client, &url).await
}

/// GET of a complete URL with the session cookie (the cookie store of the client sends it).
async fn get_url(client: &Client, url: &str) -> (u16, HeaderMap, Vec<u8>) {
    let resp = client.http.get(url).send().await.unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    (status, headers, resp.bytes().await.unwrap().to_vec())
}

/// Asserts the headers every successful preview and download carries.
fn assert_common(headers: &HeaderMap) {
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["cache-control"], "private, no-store");
}

/// Test 1: a PNG preview is `image/png`, `nosniff`, `no-store`, and its bytes equal the file.
#[tokio::test]
async fn png_preview_is_inline_with_server_type_and_exact_bytes() {
    let (_tmp, root) = project();
    fs::write(root.join("img.png"), PNG).unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, headers, body) = get(&client, routes::FILES_PREVIEW, &id, "img.png").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["content-security-policy"], "sandbox");
    assert_common(&headers);
    assert_eq!(body, PNG);
}

/// The content type is never taken from the query: `type=text/html` (and `content_type=`, `mime=`) on a PNG still gives
/// `image/png`, on preview and on download.
#[tokio::test]
async fn content_type_is_never_taken_from_the_query() {
    let (_tmp, root) = project();
    fs::write(root.join("img.png"), PNG).unwrap();
    let (_server, client, id) = start(&root).await;
    for param in ["type=text/html", "content_type=text/html", "mime=text/html", "contentType=text/html"] {
        let url = format!(
            "{}{}?root={}&path={}&{}",
            client.base,
            routes::FILES_PREVIEW,
            enc(&id),
            enc("img.png"),
            param.replace('/', "%2F")
        );
        let (status, headers, body) = get_url(&client, &url).await;
        assert_eq!(status, 200, "{param}");
        assert_eq!(headers["content-type"], "image/png", "{param} must not change the content type");
        assert_eq!(body, PNG, "{param}");
    }
}

/// Test 2: SVG (with script) is 415 on preview and `attachment` on download.
#[tokio::test]
async fn svg_is_never_inline() {
    let (_tmp, root) = project();
    fs::write(
        root.join("a.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
    )
    .unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, _, _) = get(&client, routes::FILES_PREVIEW, &id, "a.svg").await;
    assert_eq!(status, 415);
    let (status, headers, _) = get(&client, routes::FILES_DOWNLOAD, &id, "a.svg").await;
    assert_eq!(status, 200);
    assert!(headers["content-disposition"].to_str().unwrap().starts_with("attachment;"));
    assert_eq!(headers["content-type"], "application/octet-stream");
}

/// Test 3: a PDF preview carries `Content-Security-Policy: sandbox; default-src 'none'`.
#[tokio::test]
async fn pdf_preview_has_sandbox_csp() {
    let (_tmp, root) = project();
    fs::write(root.join("doc.pdf"), b"%PDF-1.4\nsynthetic\n").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, headers, _) = get(&client, routes::FILES_PREVIEW, &id, "doc.pdf").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "application/pdf");
    assert_eq!(headers["content-disposition"], "inline");
    assert_eq!(headers["content-security-policy"], "sandbox; default-src 'none'");
    assert_common(&headers);
}

/// Test 4: `a"b;cé.txt` downloads as `a_b_c_.txt`.
#[tokio::test]
async fn download_name_is_sanitised_exactly() {
    let (_tmp, root) = project();
    fs::write(root.join("a\"b;cé.txt"), "hi\n").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, headers, body) = get(&client, routes::FILES_DOWNLOAD, &id, "a\"b;cé.txt").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-disposition"], "attachment; filename=\"a_b_c_.txt\"");
    assert_eq!(body, b"hi\n");
    assert_common(&headers);
}

/// Test 5: a long name is cut to 200 bytes and keeps its `.txt` suffix.
#[tokio::test]
async fn long_name_is_cut_to_200_bytes_keeping_extension() {
    let (_tmp, root) = project();
    let name = format!("{}.txt", "n".repeat(246));
    assert_eq!(name.len(), 250);
    fs::write(root.join(&name), "x").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, headers, _) = get(&client, routes::FILES_DOWNLOAD, &id, &name).await;
    assert_eq!(status, 200);
    let value = headers["content-disposition"].to_str().unwrap();
    let file = value.strip_prefix("attachment; filename=\"").unwrap().strip_suffix('"').unwrap();
    assert_eq!(file.len(), 200);
    assert!(std::path::Path::new(file).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")));
}

/// Test 6: a GET without the session cookie is 401.
#[tokio::test]
async fn preview_and_download_need_the_session_cookie() {
    let (_tmp, root) = project();
    fs::write(root.join("img.png"), PNG).unwrap();
    let (server, _client, id) = start(&root).await;
    let bare = reqwest::Client::new();
    for route in [routes::FILES_PREVIEW, routes::FILES_DOWNLOAD] {
        let url = format!("{}{route}?root={}&path=img.png", server.url(""), enc(&id));
        let resp = bare.get(url).send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 401, "{route}");
    }
}

/// Test 7: `path=..%2Fsecret` is 400 `InvalidPath` on both routes; a symlink out of the root is refused too.
#[tokio::test]
async fn traversal_and_symlink_escape_are_refused() {
    let (tmp, root) = project();
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.path().join("outside/secret.txt"), root.join("link.txt")).unwrap();
    let (_server, client, id) = start(&root).await;
    let abs = root.display().to_string();
    for route in [routes::FILES_PREVIEW, routes::FILES_DOWNLOAD] {
        let url = format!("{}{route}?root={}&path=..%2Fsecret", client.base, enc(&id));
        let (status, _, body) = get_url(&client, &url).await;
        assert_eq!(status, 400, "{route}");
        assert!(String::from_utf8_lossy(&body).contains("invalid path"));
        let (status, _, body) = get(&client, route, &id, "link.txt").await;
        assert_eq!(status, 400, "{route} symlink");
        let text = String::from_utf8_lossy(&body);
        assert!(!text.contains("OUTSIDE-SECRET") && !text.contains(&abs), "{text}");
    }
}

/// Test 8: the kind decides, not the name. PNG bytes named `.txt` download and do not preview; text named `.png`
/// does not preview as an image; an `.html` file with a script is an attachment, never inline.
#[tokio::test]
async fn kind_decides_and_html_is_attachment() {
    let (_tmp, root) = project();
    fs::write(root.join("pic.txt"), PNG).unwrap();
    fs::write(root.join("text.png"), "plain text\n").unwrap();
    fs::write(root.join("page.html"), "<script>alert(1)</script>").unwrap();
    let (_server, client, id) = start(&root).await;
    for name in ["pic.txt", "text.png", "page.html"] {
        let (status, _, _) = get(&client, routes::FILES_PREVIEW, &id, name).await;
        assert_eq!(status, 415, "{name}");
        let (status, headers, _) = get(&client, routes::FILES_DOWNLOAD, &id, name).await;
        assert_eq!(status, 200, "{name}");
        assert!(headers["content-disposition"].to_str().unwrap().starts_with("attachment;"));
        assert_eq!(headers["content-type"], "application/octet-stream");
        assert_common(&headers);
    }
}

/// A download of a multi-chunk file (200 KiB, over three 64 KiB chunks) returns exactly the file's bytes.
#[tokio::test]
async fn download_streams_every_chunk() {
    let (_tmp, root) = project();
    let data: Vec<u8> = (0..200 * 1024usize).map(|i| u8::try_from(i % 251).unwrap()).collect();
    fs::write(root.join("big.bin"), &data).unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, headers, body) = get(&client, routes::FILES_DOWNLOAD, &id, "big.bin").await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-length"], data.len().to_string().as_str());
    assert!(body == data, "streamed bytes differ from the file");
}

/// A preview above 50 MiB is 413; an unknown project root is 404; a sub-folder path that is a directory is 400.
#[tokio::test]
async fn size_cap_and_unknown_root() {
    let (_tmp, root) = project();
    let big = fs::File::create(root.join("big.png")).unwrap();
    big.set_len(50 * 1024 * 1024 + 1).unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, _, _) = get(&client, routes::FILES_PREVIEW, &id, "big.png").await;
    assert_eq!(status, 413);
    let (status, _, _) = get(&client, routes::FILES_DOWNLOAD, "no-such-project", "big.png").await;
    assert_eq!(status, 404);
    let (status, _, _) = get(&client, routes::FILES_DOWNLOAD, &id, "sub").await;
    assert_eq!(status, 400);
}

/// Hostile names: quote, semicolon, DEL, non-ASCII and a control character each become `_`, so the header holds
/// only the allowlist. A backslash in the request path is refused by `WorkspacePath` with 400.
#[tokio::test]
async fn hostile_names_yield_safe_headers() {
    let (_tmp, root) = project();
    let name = "x\";é\u{1}\u{7f}y.txt";
    fs::write(root.join(name), "v").unwrap();
    let (_server, client, id) = start(&root).await;
    let (status, headers, _) = get(&client, routes::FILES_DOWNLOAD, &id, name).await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-disposition"], "attachment; filename=\"x_____y.txt\"");
    let (status, _, _) = get(&client, routes::FILES_DOWNLOAD, &id, "a\\b.txt").await;
    assert_eq!(status, 400);
}
