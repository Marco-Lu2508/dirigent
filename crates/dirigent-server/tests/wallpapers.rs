//! PFL8 acceptance tests: the wallpaper upload and its route (P5 look, D11). Images are built at run time from the
//! `image` crate or as raw headers; no fixture file is stored.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]
mod support;

use std::io::Cursor;

use dirigent_protocol::routes;
use dirigent_server::appearance::wallpaper_store::{
    WALLPAPER_MAX_BYTES, WALLPAPER_MAX_PIXELS, WallpaperError, accept, decode_calls,
};
use image::{ImageFormat, RgbImage};
use serde_json::Value;
use support::{Client, TestServer};

/// The decode counter is process-global, so the tests of this file run one at a time.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A real 4x4 PNG made by the `image` crate.
fn small_png() -> Vec<u8> {
    let img = RgbImage::from_fn(4, 4, |x, y| {
        image::Rgb([u8::try_from(x * 60).unwrap_or(0), u8::try_from(y * 60).unwrap_or(0), 128])
    });
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, ImageFormat::Png).expect("encode");
    out.into_inner()
}

/// CRC-32 (IEEE) of `data`, bit by bit; used only to build a PNG header that is well-formed.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A PNG that is only a signature and an IHDR chunk of the given size: enough for the header check, no pixels.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(b"IHDR");
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(&ihdr);
    out.extend_from_slice(&crc32(&ihdr).to_be_bytes());
    // An empty IDAT and an IEND keep the header well-formed for the decoder's dimension read.
    let idat = b"IDAT";
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(idat);
    out.extend_from_slice(&crc32(idat).to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&crc32(b"IEND").to_be_bytes());
    out
}

/// POST of raw bytes to the wallpaper route; answers the status and the raw response bytes.
async fn upload(client: &Client, body: Vec<u8>) -> (u16, Vec<u8>) {
    client.post_bytes(routes::WALLPAPERS, &[], body).await
}

/// Acceptance 4: a 9 MB upload is refused with 413 before the decoder is started.
#[tokio::test]
async fn oversized_upload_is_413_before_decoding() {
    let _guard = SERIAL.lock().await;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut body = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    body.resize(9 * 1024 * 1024, 0);
    let before = decode_calls();
    let (status, _) = upload(&client, body).await;
    assert_eq!(status, 413);
    assert_eq!(decode_calls(), before, "the decoder must not run on an oversized upload");
}

/// Acceptance 5: an SVG renamed to `.png` is refused with 415, because its magic bytes are not an allowed image.
#[tokio::test]
async fn svg_renamed_to_png_is_415() {
    let _guard = SERIAL.lock().await;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let svg =
        b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"><script>x</script></svg>".to_vec();
    let (status, _) = upload(&client, svg).await;
    assert_eq!(status, 415);
}

/// A real PNG is stored and answered with an id; `GET` serves it as `image/png` with `nosniff`.
#[tokio::test]
async fn png_is_stored_and_served_with_its_format_type() {
    let _guard = SERIAL.lock().await;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let (status, body) = upload(&client, small_png()).await;
    assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
    let id = serde_json::from_slice::<Value>(&body).expect("json")["id"].as_str().expect("id").to_owned();
    let resp =
        client.http.get(format!("{}{}/{id}", client.base, routes::WALLPAPERS)).send().await.expect("get");
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.headers()["content-type"], "image/png");
    assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
    let bytes = resp.bytes().await.expect("bytes");
    assert!(image::load_from_memory(&bytes).is_ok(), "the stored wallpaper must decode");
}

/// A PNG signature followed by garbage is refused with 400: the type is right, the content is not an image.
#[tokio::test]
async fn corrupt_png_is_400() {
    let _guard = SERIAL.lock().await;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let mut body = png_header(4, 4);
    body.truncate(20);
    body.extend_from_slice(&[0xFF; 32]);
    let (status, _) = upload(&client, body).await;
    assert_eq!(status, 400);
}

/// A header of 8001 x 5001 pixels (over 40 megapixels) is refused with 413 before any decoding.
#[tokio::test]
async fn too_many_pixels_is_413_before_decoding() {
    let _guard = SERIAL.lock().await;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    let body = png_header(8001, 5001);
    assert!(u64::from(8001u32) * u64::from(5001u32) > WALLPAPER_MAX_PIXELS);
    let before = decode_calls();
    let (status, _) = upload(&client, body).await;
    assert_eq!(status, 413);
    assert_eq!(decode_calls(), before);
}

/// The size cap is exact at the store level: one byte over the cap is `TooLarge` and never reaches the decoder.
#[tokio::test]
async fn store_refuses_one_byte_over_the_cap_without_decoding() {
    let _guard = SERIAL.lock().await;
    let mut body = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    body.resize(WALLPAPER_MAX_BYTES + 1, 0);
    let before = decode_calls();
    assert_eq!(accept(&body), Err(WallpaperError::TooLarge));
    assert_eq!(decode_calls(), before);
}

/// Ids that are not UUIDs (path tricks included) are 404 and never touch the file system.
#[tokio::test]
async fn unknown_or_hostile_ids_are_404() {
    let _guard = SERIAL.lock().await;
    let server = TestServer::start().await;
    let client = Client::pair(&server).await;
    for id in ["not-a-uuid", "..%2F..%2Fetc%2Fpasswd", "00000000-0000-0000-0000-000000000000"] {
        let (status, _) = client.get_bytes(&format!("{}/{id}", routes::WALLPAPERS)).await;
        assert_eq!(status, 404, "id {id}");
    }
}
