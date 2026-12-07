//! P5 PFM1 acceptance test 5: capture of a solid red 320x240 root window from a real Xvfb, and the JPEG path without
//! one. The Xvfb test is skipped with a printed reason when `Xvfb` is not on `PATH` and `DIRIGENT_REQUIRE_XVFB` is
//! unset; CI sets the variable, so there the test cannot be skipped.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, clippy::print_stderr)]

use std::path::Path;

use dirigent_desktop::capture::{FrameSource, RawFrame, X11Source};
use dirigent_desktop::{jpeg, xvfb};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

/// True when an executable named `Xvfb` is on `PATH`.
fn xvfb_on_path() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join("Xvfb").is_file()))
}

/// The mean of one channel (0 red, 1 green, 2 blue) of decoded RGB pixels.
fn mean(rgb: &[u8], channel: usize) -> f64 {
    let (pixels, _) = rgb.as_chunks::<3>();
    let sum: u32 = pixels.iter().map(|p| u32::from(p[channel])).sum();
    f64::from(sum) / f64::from(u32::try_from(pixels.len()).unwrap())
}

/// Decodes JPEG bytes to RGB.
fn decode(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg).unwrap().to_rgb8();
    (image.width(), image.height(), image.into_raw())
}

/// A solid red frame survives the JPEG encode with a mean red channel above 200 (no X server needed).
#[test]
fn jpeg_of_a_red_frame_decodes_red() {
    let frame = RawFrame { width: 320, height: 240, rgb: [255, 0, 0].repeat(320 * 240) };
    let bytes = jpeg::encode(&frame, 60).unwrap();
    let (w, h, rgb) = decode(&bytes);
    assert_eq!((w, h), (320, 240));
    assert!(mean(&rgb, 0) > 200.0 && mean(&rgb, 1) < 60.0);
    let bad = RawFrame { width: 320, height: 240, rgb: vec![0; 10] };
    assert!(jpeg::encode(&bad, 60).is_err(), "a short buffer is refused");
}

/// Test 5: a red root window of a real Xvfb comes back as a red JPEG.
#[tokio::test]
async fn captures_a_red_root_window_from_a_real_xvfb() {
    if !xvfb_on_path() {
        assert!(
            std::env::var_os("DIRIGENT_REQUIRE_XVFB").is_none(),
            "DIRIGENT_REQUIRE_XVFB is set but Xvfb is not on PATH"
        );
        eprintln!("SKIPPED captures_a_red_root_window_from_a_real_xvfb: Xvfb is not on PATH");
        return;
    }
    let lock_dir = Path::new("/tmp");
    let socket_dir = Path::new("/tmp/.X11-unix");
    xvfb::ensure_socket_dir(socket_dir).unwrap();
    let display = xvfb::pick_display(lock_dir, socket_dir).unwrap();
    let mut child = xvfb::spawn("Xvfb", display, 320, 240).await.unwrap();
    xvfb::wait_ready(&xvfb::lock_path(lock_dir, display), &mut child).await.unwrap();
    let name = format!(":{display}");
    let result = tokio::task::spawn_blocking(move || {
        let mut source = None;
        for _ in 0..50 {
            if let Ok(found) = X11Source::connect(&name) {
                source = Some(found);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let (conn, num) = RustConnection::connect(Some(&name)).unwrap();
        let root = conn.setup().roots[num].root;
        let red = ChangeWindowAttributesAux::new().background_pixel(0x00ff_0000);
        conn.change_window_attributes(root, &red).unwrap().check().unwrap();
        conn.clear_area(false, root, 0, 0, 0, 0).unwrap().check().unwrap();
        conn.flush().unwrap();
        let frame = source.expect("source").grab().unwrap();
        jpeg::encode(&frame, 60).unwrap()
    })
    .await;
    child.start_kill().unwrap();
    let _ = child.wait().await;
    let _ = std::fs::remove_file(xvfb::lock_path(lock_dir, display));
    let (w, h, rgb) = decode(&result.unwrap());
    assert_eq!((w, h), (320, 240));
    assert!(mean(&rgb, 0) > 200.0, "mean red {}", mean(&rgb, 0));
}
