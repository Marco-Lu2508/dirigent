//! JPEG encoding of captured frames, with the `image` crate the workspace already pins (JPEG feature only).

use image::ExtendedColorType;
use image::codecs::jpeg::JpegEncoder;

use crate::capture::RawFrame;
use crate::error::DesktopError;

/// Encodes an RGB frame as JPEG at `quality` (1 to 100).
///
/// # Errors
/// [`DesktopError::Encode`] when the buffer does not match the size or the encoder fails.
pub fn encode(frame: &RawFrame, quality: u8) -> Result<Vec<u8>, DesktopError> {
    let expected = u64::from(frame.width) * u64::from(frame.height) * 3;
    if frame.width == 0 || frame.height == 0 || expected != frame.rgb.len() as u64 {
        return Err(DesktopError::Encode);
    }
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100))
        .encode(&frame.rgb, frame.width, frame.height, ExtendedColorType::Rgb8)
        .map_err(|_| DesktopError::Encode)?;
    Ok(out)
}
