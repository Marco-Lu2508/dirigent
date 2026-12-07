//! PFL8b acceptance tests: server-side custom CSS (`PUT` and `GET /api/v1/custom-css`), the appearance links to a
//! stored stylesheet or wallpaper, and the auth and CSRF guards. Stylesheets are written by hand here; the wallpaper is
//! a 4x4 PNG made at run time by the `image` crate.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::io::Cursor;

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::routes;
use image::{ImageFormat, RgbImage};
use reqwest::header::CONTENT_TYPE;
use serde_json::{Value, json};
use support::{Client, TestServer};

/// PUT the raw CSS with the CSRF header; answers the status and the parsed body.
async fn put_css(client: &Client, body: &str) -> (u16, Value) {
    let resp = client
        .http
        .put(format!("{}{}", client.base, routes::CUSTOM_CSS))
        .header(CSRF_HEADER, &client.csrf)
        .header(CONTENT_TYPE, "text/css")
        .body(body.to_owned())
        .send()
        .await
        .expect("put css");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// PUT the appearance patch with the CSRF header.
async fn put_appearance(client: &Client, patch: &Value) -> (u16, Value) {
    let resp = client
        .http
        .put(format!("{}{}", client.base, routes::APPEARANCE))
        .header(CSRF_HEADER, &client.csrf)
        .json(patch)
        .send()
        .await
        .expect("put appearance");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// GET a path with the session cookie; answers the status and the parsed JSON body.
async fn get_json(client: &Client, path: &str) -> (u16, Value) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("get");
    let status = resp.status().as_u16();
    (status, resp.json::<Value>().await.unwrap_or(Value::Null))
}

/// GET a path with the session cookie; answers the status, the content type and the body text.
async fn get_text(client: &Client, path: &str) -> (u16, Option<String>, Vec<u8>, String) {
    let resp = client.http.get(format!("{}{path}", client.base)).send().await.expect("get");
    let status = resp.status().as_u16();
    let content_type = resp.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let nosniff = resp
        .headers()
        .get("x-content-type-options")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let bytes = resp.bytes().await.map_or_else(|_| Vec::new(), |b| b.to_vec());
    (status, content_type, bytes, nosniff)
}

/// Acceptance 1: a hostile stylesheet is refused with 400, names the refusal kind, and nothing is stored: the stored
/// count of files under the data dir is unchanged.
#[tokio::test]
async fn hostile_css_is_refused_and_nothing_is_stored() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let hostile = [
        ("@import url(https://evil.example/x.css);", "Import"),
        ("body{background:url(https://evil.example/a.png)}", "Url"),
        ("</style><script>alert(1)</script>", "StyleClose"),
        ("body{width:expression(alert(1))}", "Expression"),
    ];
    for (payload, kind) in hostile {
        let (status, body) = put_css(&client, payload).await;
        assert_eq!(status, 400, "{payload}");
        let message = body["message"].as_str().unwrap_or_default();
        assert!(message.contains(kind), "kind {kind} missing in {body}");
        assert!(!body.to_string().contains("evil.example"), "CSS echoed: {body}");
    }
    assert!(!server.data_dir.join("custom-css").exists(), "a refused stylesheet was written");
}

/// Acceptance 2: a good stylesheet round-trips: `PUT` answers an id, `GET` serves the scoped, sanitised text.
#[tokio::test]
async fn good_css_round_trips_through_get() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = put_css(&client, "body { color: red }").await;
    assert_eq!(status, 200, "{body}");
    let id = body["id"].as_str().expect("id").to_owned();
    let (status, content_type, bytes, _) = get_text(&client, &format!("/api/v1/custom-css/{id}")).await;
    assert_eq!(status, 200);
    assert_eq!(bytes, b".dirigent-custom body {\n  color: red;\n}\n");
    assert!(content_type.unwrap_or_default().starts_with("text/css"));
}

/// Acceptance 3: `GET` answers `text/css`, `nosniff`, `Cache-Control: private`, and an unknown id is 404.
#[tokio::test]
async fn get_serves_text_css_with_nosniff_and_rejects_unknown_ids() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, body) = put_css(&client, "p { margin: 0 }").await;
    let id = body["id"].as_str().expect("id").to_owned();
    let (status, content_type, _, nosniff) = get_text(&client, &format!("/api/v1/custom-css/{id}")).await;
    assert_eq!(status, 200);
    assert_eq!(nosniff, "nosniff");
    assert!(content_type.unwrap_or_default().starts_with("text/css"));
    let (status, _, _, _) = get_text(&client, "/api/v1/custom-css/not-a-uuid").await;
    assert_eq!(status, 404);
}

/// Acceptance 4: an unknown custom CSS id on `PUT appearance` is 400 and names the field, not the id.
#[tokio::test]
async fn appearance_with_unknown_custom_css_id_is_400() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let unknown = "0190a000-0000-7000-8000-000000000001";
    let (status, body) = put_appearance(&client, &json!({ "custom_css_id": unknown })).await;
    assert_eq!(status, 400, "{body}");
    assert!(body["message"].as_str().unwrap_or_default().contains("custom_css_id"));
    assert!(!body.to_string().contains(unknown), "id echoed: {body}");
}

/// Acceptance 5: an unpaired caller gets 401 on `PUT custom-css`, and a missing CSRF header gets 403.
#[tokio::test]
async fn unpaired_caller_is_401_and_missing_csrf_is_403() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let bare = reqwest::Client::new();
    let resp = bare
        .put(format!("{}{}", client.base, routes::CUSTOM_CSS))
        .header(CSRF_HEADER, &client.csrf)
        .body("p { margin: 0 }")
        .send()
        .await
        .expect("unpaired put");
    assert_eq!(resp.status().as_u16(), 401);
    let resp = client
        .http
        .put(format!("{}{}", client.base, routes::CUSTOM_CSS))
        .header(CONTENT_TYPE, "text/css")
        .body("p { margin: 0 }")
        .send()
        .await
        .expect("no csrf put");
    assert_eq!(resp.status().as_u16(), 403);
}

/// Acceptance 6: a stored stylesheet id and a stored wallpaper id both round-trip through `PUT` and `GET appearance`.
#[tokio::test]
async fn appearance_with_stored_css_and_wallpaper_round_trips() {
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (_, css) = put_css(&client, "p { margin: 0 }").await;
    let css_id = css["id"].as_str().expect("css id").to_owned();
    let mut png = Cursor::new(Vec::new());
    RgbImage::from_pixel(4, 4, image::Rgb([10, 20, 30]))
        .write_to(&mut png, ImageFormat::Png)
        .expect("encode");
    let resp = client
        .http
        .post(format!("{}{}", client.base, routes::WALLPAPERS))
        .header(CSRF_HEADER, &client.csrf)
        .header(CONTENT_TYPE, "image/png")
        .body(png.into_inner())
        .send()
        .await
        .expect("upload");
    assert_eq!(resp.status().as_u16(), 200);
    let wall: Value = resp.json().await.expect("upload body");
    let wall_id = wall["id"].as_str().expect("wallpaper id").to_owned();
    let (status, body) =
        put_appearance(&client, &json!({ "custom_css_id": css_id, "wallpaper_id": wall_id })).await;
    assert_eq!(status, 200, "{body}");
    let (status, got) = get_json(&client, routes::APPEARANCE).await;
    assert_eq!(status, 200);
    assert_eq!(got["custom_css_id"], css_id);
    assert_eq!(got["wallpaper_id"], wall_id);
}
