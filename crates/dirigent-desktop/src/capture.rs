//! Frame capture: `GetImage` of the root window through a pure-Rust `x11rb` connection.
//!
//! The shared-memory path (`MIT-SHM`) needs unsafe code in the `x11rb` binding, which the workspace forbids, so the
//! plain `GetImage` request is the only path (the spec's fallback). The pixel conversion is a pure function, so it
//! is tested without an X server.

use std::sync::Arc;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder};
use x11rb::rust_connection::RustConnection;

use crate::error::DesktopError;

/// One captured screen, tightly packed RGB (three bytes per pixel, row by row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 3` bytes.
    pub rgb: Vec<u8>,
}

/// Something that yields frames of a display. Blocking: the supervisor calls it inside `spawn_blocking`.
pub trait FrameSource: Send {
    /// Captures the screen once.
    ///
    /// # Errors
    /// [`DesktopError::Capture`] when the display cannot be read.
    fn grab(&mut self) -> Result<RawFrame, DesktopError>;
}

/// Opens a [`FrameSource`] for a display name such as `:99`. Blocking.
pub type SourceFactory = Arc<dyn Fn(&str) -> Result<Box<dyn FrameSource>, DesktopError> + Send + Sync>;

/// The `x11rb` source of a real X server.
pub struct X11Source {
    conn: RustConnection,
    root: u32,
    width: u16,
    height: u16,
    masks: (u32, u32, u32),
    msb_first: bool,
}

impl X11Source {
    /// Connects to `display` and reads the root window's geometry and pixel layout.
    ///
    /// # Errors
    /// [`DesktopError::Capture`] when the connection fails or the pixel layout is not 32 bits per pixel.
    pub fn connect(display: &str) -> Result<Self, DesktopError> {
        let (conn, screen_num) = RustConnection::connect(Some(display)).map_err(|_| DesktopError::Capture)?;
        let setup = conn.setup();
        let screen = setup.roots.get(screen_num).ok_or(DesktopError::Capture)?;
        let layout_ok = setup
            .pixmap_formats
            .iter()
            .any(|format| format.depth == screen.root_depth && format.bits_per_pixel == 32);
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|depth| depth.depth == screen.root_depth)
            .flat_map(|depth| depth.visuals.iter())
            .find(|visual| visual.visual_id == screen.root_visual)
            .ok_or(DesktopError::Capture)?;
        if !layout_ok {
            return Err(DesktopError::Capture);
        }
        Ok(Self {
            root: screen.root,
            width: screen.width_in_pixels,
            height: screen.height_in_pixels,
            masks: (visual.red_mask, visual.green_mask, visual.blue_mask),
            msb_first: setup.image_byte_order == ImageOrder::MSB_FIRST,
            conn,
        })
    }

    /// The factory the supervisor uses for a real display.
    #[must_use]
    pub fn factory() -> SourceFactory {
        Arc::new(|display| Ok(Box::new(X11Source::connect(display)?) as Box<dyn FrameSource>))
    }
}

impl FrameSource for X11Source {
    fn grab(&mut self) -> Result<RawFrame, DesktopError> {
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, self.width, self.height, u32::MAX)
            .map_err(|_| DesktopError::Capture)?
            .reply()
            .map_err(|_| DesktopError::Capture)?;
        let (width, height) = (u32::from(self.width), u32::from(self.height));
        let rgb = pixels_to_rgb(&reply.data, width, height, self.masks, self.msb_first)
            .ok_or(DesktopError::Capture)?;
        Ok(RawFrame { width, height, rgb })
    }
}

/// One colour channel of a 32-bit pixel, scaled to 0..=255 by its mask.
fn channel(pixel: u32, mask: u32) -> u8 {
    let bits = mask.count_ones();
    if bits == 0 || bits > 16 {
        return 0;
    }
    let value = u64::from((pixel & mask) >> mask.trailing_zeros());
    u8::try_from(value * 255 / ((1_u64 << bits) - 1)).unwrap_or(u8::MAX)
}

/// Converts 32-bit `ZPixmap` data to packed RGB. `masks` are the (red, green, blue) masks of the visual; `msb_first`
/// is the server's image byte order. `None` when the data is shorter than the size says.
#[must_use]
pub fn pixels_to_rgb(
    data: &[u8],
    width: u32,
    height: u32,
    masks: (u32, u32, u32),
    msb_first: bool,
) -> Option<Vec<u8>> {
    let count = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
    let bytes = data.get(..count.checked_mul(4)?)?;
    let mut rgb = Vec::with_capacity(count * 3);
    let (pixels, _) = bytes.as_chunks::<4>();
    for &raw in pixels {
        let pixel = if msb_first { u32::from_be_bytes(raw) } else { u32::from_le_bytes(raw) };
        rgb.extend_from_slice(&[channel(pixel, masks.0), channel(pixel, masks.1), channel(pixel, masks.2)]);
    }
    Some(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MASKS: (u32, u32, u32) = (0x00ff_0000, 0x0000_ff00, 0x0000_00ff);

    /// Little-endian BGRX bytes of a pure red pixel become (255, 0, 0).
    #[test]
    fn converts_little_endian_pixels() {
        let rgb = pixels_to_rgb(&[0, 0, 255, 0, 10, 20, 30, 0], 2, 1, MASKS, false).unwrap();
        assert_eq!(rgb, vec![255, 0, 0, 30, 20, 10]);
    }

    /// The same pixel in big-endian order (XRGB bytes) gives the same colour.
    #[test]
    fn converts_big_endian_pixels() {
        let rgb = pixels_to_rgb(&[0, 255, 0, 0], 1, 1, MASKS, true).unwrap();
        assert_eq!(rgb, vec![255, 0, 0]);
    }

    /// Short data is refused instead of read past its end.
    #[test]
    fn refuses_short_data() {
        assert_eq!(pixels_to_rgb(&[0; 7], 2, 1, MASKS, false), None);
    }
}
