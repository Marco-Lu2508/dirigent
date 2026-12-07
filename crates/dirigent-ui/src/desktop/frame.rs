//! Frames of the virtual desktop (P5 PFM2 test 5). `apply_frame` is the reducer: a frame whose sequence number is not
//! above the last one is dropped. `draw` shows the newest frame on a canvas: the JPEG bytes go into a blob URL, the
//! blob URL into an image element, and the image is drawn and the URL revoked. The frame is the only untrusted data
//! here; it reaches the DOM through the image source, never through `inner_html`.

use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement, Url};

use super::DesktopState;

/// The newest frame of the desktop, as the server sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Sequence number of the frame.
    pub seq: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Base64 of the JPEG bytes.
    pub jpeg_b64: String,
}

/// Stores the frame when it is newer than the last one. Returns `false` and changes nothing when it is not.
#[must_use]
pub fn apply_frame(state: &mut DesktopState, seq: u64, width: u32, height: u32, jpeg_b64: &str) -> bool {
    if seq <= state.last_seq {
        return false;
    }
    state.last_seq = seq;
    state.frame = Some(Frame { seq, width, height, jpeg_b64: jpeg_b64.to_owned() });
    true
}

/// Maps a point of the shown canvas to a point of the frame, scaled by the frame size over the shown size, and clamped
/// to the frame. A shown size of zero maps one to one.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn scale_point(offset: (f64, f64), shown: (f64, f64), frame: (u32, u32)) -> (u32, u32) {
    let scale_x = if shown.0 > 0.0 { f64::from(frame.0) / shown.0 } else { 1.0 };
    let scale_y = if shown.1 > 0.0 { f64::from(frame.1) / shown.1 } else { 1.0 };
    let max_x = f64::from(frame.0.saturating_sub(1));
    let max_y = f64::from(frame.1.saturating_sub(1));
    let x = (offset.0 * scale_x).round().clamp(0.0, max_x) as u32;
    let y = (offset.1 * scale_y).round().clamp(0.0, max_y) as u32;
    (x, y)
}

/// Draws `frame` on `canvas`, sized to the frame. Returns `None` when a browser call fails; the frame is then not shown.
#[allow(clippy::cast_possible_truncation)]
pub fn draw(canvas: &HtmlCanvasElement, frame: &Frame) -> Option<()> {
    let binary = web_sys::window()?.atob(&frame.jpeg_b64).ok()?;
    // `atob` returns one character per byte, each below 256.
    let bytes: Vec<u8> = binary.chars().map(|c| c as u32 as u8).collect();
    let array = web_sys::js_sys::Uint8Array::from(bytes.as_slice());
    let parts = web_sys::js_sys::Array::new();
    parts.push(&array);
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type("image/jpeg");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts.into(), &bag).ok()?;
    let url = Url::create_object_url_with_blob(&blob).ok()?;
    let image = HtmlImageElement::new().ok()?;

    let (canvas_c, image_c, url_c) = (canvas.clone(), image.clone(), url.clone());
    let (width, height) = (frame.width, frame.height);
    let on_load = web_sys::js_sys::Function::from(wasm_bindgen::prelude::Closure::once_into_js(move || {
        paint(&canvas_c, &image_c, width, height);
        let _ = Url::revoke_object_url(&url_c);
    }));
    let url_e = url.clone();
    let on_error = wasm_bindgen::prelude::Closure::once_into_js(move || {
        let _ = Url::revoke_object_url(&url_e);
    });
    image.set_onload(Some(&on_load));
    image.set_onerror(Some(on_error.unchecked_ref()));
    image.set_src(&url);
    Some(())
}

/// Sizes the canvas to the frame and draws the decoded image on it.
fn paint(canvas: &HtmlCanvasElement, image: &HtmlImageElement, width: u32, height: u32) -> Option<()> {
    canvas.set_width(width);
    canvas.set_height(height);
    let context = canvas.get_context("2d").ok()??.dyn_into::<CanvasRenderingContext2d>().ok()?;
    context
        .draw_image_with_html_image_element_and_dw_and_dh(
            image,
            0.0,
            0.0,
            f64::from(width),
            f64::from(height),
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> DesktopState {
        DesktopState::default()
    }

    /// Test 5: a frame with seq 3 after seq 5 is dropped; the newer one is kept.
    #[test]
    fn lower_sequence_is_dropped() {
        let mut state = state();
        assert!(apply_frame(&mut state, 5, 8, 8, "AAAA"));
        assert!(!apply_frame(&mut state, 3, 8, 8, "BBBB"));
        assert_eq!(state.last_seq, 5);
        assert_eq!(state.frame.as_ref().map(|f| f.jpeg_b64.as_str()), Some("AAAA"));
        assert!(apply_frame(&mut state, 6, 8, 8, "CCCC"));
    }

    #[test]
    fn equal_sequence_is_dropped() {
        let mut state = state();
        assert!(apply_frame(&mut state, 2, 8, 8, "AAAA"));
        assert!(!apply_frame(&mut state, 2, 8, 8, "BBBB"));
    }

    #[test]
    fn point_is_scaled_to_the_frame_and_clamped() {
        assert_eq!(scale_point((50.0, 25.0), (100.0, 50.0), (200, 100)), (100, 50));
        assert_eq!(scale_point((-5.0, 300.0), (100.0, 50.0), (200, 100)), (0, 99));
        assert_eq!(scale_point((10.0, 10.0), (0.0, 0.0), (200, 100)), (10, 10));
    }

    /// A frame event goes through the same reducer as `apply_frame`.
    #[test]
    fn frame_event_uses_the_reducer() {
        use dirigent_types::DesktopEvent;
        let mut state = state();
        super::super::apply_event(
            &mut state,
            &DesktopEvent::Frame { seq: 1, width: 4, height: 4, jpeg_b64: "AAAA".into() },
        );
        assert_eq!(state.last_seq, 1);
    }
}
