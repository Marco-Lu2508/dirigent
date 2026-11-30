//! The browser UI, embedded into the binary. Serves files with the right MIME type and cache policy, and falls back to
//! `index.html` for client-side routes.

use std::borrow::Cow;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

/// The UI build output, embedded at compile time. `build.rs` writes a placeholder when the folder is missing.
#[derive(RustEmbed)]
#[folder = "../dirigent-ui/dist"]
pub struct UiAssets;

/// Entry document of the UI. Always served with `no-cache`.
pub const INDEX: &str = "index.html";
/// Cache policy of content-hashed assets: they never change under the same name.
pub const IMMUTABLE_CACHE: &str = "public, max-age=31536000, immutable";
/// Cache policy of everything else: revalidate on every load.
pub const NO_CACHE: &str = "no-cache";
/// MIME type of WebAssembly, which browsers require for streaming compilation.
pub const WASM_MIME: &str = "application/wasm";

/// Returns whether `path` names a content-hashed build asset such as `dirigent-ui-1a2b3c4d5e6f.wasm`: the file stem
/// ends in `-` followed by at least eight hexadecimal digits.
#[must_use]
pub fn is_hashed_asset(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, _ext)) = name.rsplit_once('.') else {
        return false;
    };
    // trunk names wasm output `<name>-<hash>_bg.wasm`; strip the `_bg` suffix before looking for the hash.
    let stem = stem.strip_suffix("_bg").unwrap_or(stem);
    stem.rsplit_once('-')
        .is_some_and(|(_, hash)| hash.len() >= 8 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The `Cache-Control` value for the file at `path`.
#[must_use]
pub fn cache_control(path: &str) -> &'static str {
    if is_hashed_asset(path) { IMMUTABLE_CACHE } else { NO_CACHE }
}

/// The MIME type for `path`: `application/wasm` for `.wasm`, otherwise the type guessed from the extension.
#[must_use]
pub fn mime_for(path: &str) -> String {
    let is_wasm = path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("wasm"));
    if is_wasm {
        return WASM_MIME.to_owned();
    }
    mime_guess::from_path(path).first_or_octet_stream().essence_str().to_owned()
}

/// Serves the UI for a request. `lookup` returns the bytes of an embedded file by its relative path.
///
/// Rules: only GET and HEAD are served; `/api/` paths are never answered here; the root and any extension-less path
/// that is not a file return `index.html`; a missing file with an extension is a 404.
pub fn respond<F>(lookup: F, method: &Method, uri: &Uri) -> Response
where
    F: Fn(&str) -> Option<Cow<'static, [u8]>>,
{
    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET, HEAD")]).into_response();
    }
    let path = uri.path().trim_start_matches('/');
    if path == "api" || path.starts_with("api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    if path.is_empty() {
        return serve_file(&lookup, INDEX, method);
    }
    if lookup(path).is_some() {
        return serve_file(&lookup, path, method);
    }
    let has_extension = path.rsplit('/').next().is_some_and(|name| name.contains('.'));
    if has_extension {
        return StatusCode::NOT_FOUND.into_response();
    }
    serve_file(&lookup, INDEX, method)
}

fn serve_file<F>(lookup: &F, path: &str, method: &Method) -> Response
where
    F: Fn(&str) -> Option<Cow<'static, [u8]>>,
{
    let Some(data) = lookup(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut headers = HeaderMap::new();
    let content_type = HeaderValue::from_str(&mime_for(path))
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::CONTENT_TYPE, content_type);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache_control(path)));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(data.len()));
    let body = if method == Method::HEAD { Body::empty() } else { Body::from(data.into_owned()) };
    (StatusCode::OK, headers, body).into_response()
}

/// The axum fallback handler that serves the embedded UI.
pub async fn serve_ui(method: Method, uri: Uri) -> Response {
    respond(|path| UiAssets::get(path).map(|file| file.data), &method, &uri)
}
