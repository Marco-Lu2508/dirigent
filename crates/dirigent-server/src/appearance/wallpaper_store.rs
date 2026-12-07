//! Wallpaper storage (P5 look, PFL8, D11): the bytes of an upload are checked and re-encoded before they are stored.
//!
//! The order matters. The size cap is checked before anything is parsed, the format comes from the magic bytes (never
//! from the declared type), the pixel count is read from the header before any decoding, and only then is the image
//! decoded and written again in the same format, which drops the metadata. Files live under
//! `<data dir>/wallpapers/<uuid>.<ext>`; the id is a server-generated UUID and the extension comes from [`Format`].

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use image::{ImageFormat, ImageReader, Limits};

/// Largest accepted upload, in bytes. Checked before the bytes are parsed.
pub const WALLPAPER_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Largest accepted image, in pixels (width times height), read from the header before any decoding.
pub const WALLPAPER_MAX_PIXELS: u64 = 40_000_000;
/// Largest allocation the decoder may make for one image, in bytes.
const DECODE_MAX_ALLOC: u64 = 256 * 1024 * 1024;

/// Number of times the decoder has been started in this process. Tests read it to show that a refused upload never
/// reaches the decoder.
static DECODE_CALLS: AtomicUsize = AtomicUsize::new(0);

/// How many times the decoder has been started in this process.
#[must_use]
pub fn decode_calls() -> usize {
    DECODE_CALLS.load(Ordering::SeqCst)
}

/// The formats a wallpaper may be stored in. SVG and every other type are not in this list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// WebP.
    Webp,
}

impl Format {
    /// The format of `bytes` by its magic bytes, or `None` when it is none of the three.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
            Some(Self::Webp)
        } else {
            None
        }
    }

    /// The MIME type served for this format.
    #[must_use]
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    /// The file extension this format is stored under.
    #[must_use]
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    /// The `image` crate format used to decode and encode this format.
    fn image_format(self) -> ImageFormat {
        match self {
            Self::Png => ImageFormat::Png,
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Webp => ImageFormat::WebP,
        }
    }
}

/// Why an upload was refused. Each variant maps to one status in the route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallpaperError {
    /// The upload is larger than [`WALLPAPER_MAX_BYTES`]: 413.
    TooLarge,
    /// The image has more than [`WALLPAPER_MAX_PIXELS`] pixels: 413.
    TooManyPixels,
    /// The magic bytes are not PNG, JPEG or WebP (an SVG renamed to `.png` is one of these): 415.
    UnsupportedType,
    /// The bytes have the right magic but do not decode: 400.
    Corrupt,
}

/// A checked and re-encoded wallpaper, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// The format of the stored bytes.
    pub format: Format,
    /// The re-encoded image, without the metadata of the upload.
    pub bytes: Vec<u8>,
}

/// Checks `bytes` and returns the re-encoded wallpaper.
///
/// # Errors
///
/// Returns the [`WallpaperError`] of the first check that fails, in the order of the module comment.
pub fn accept(bytes: &[u8]) -> Result<Accepted, WallpaperError> {
    if bytes.len() > WALLPAPER_MAX_BYTES {
        return Err(WallpaperError::TooLarge);
    }
    let format = Format::sniff(bytes).ok_or(WallpaperError::UnsupportedType)?;
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format.image_format())
        .into_dimensions()
        .map_err(|_| WallpaperError::Corrupt)?;
    if u64::from(width) * u64::from(height) > WALLPAPER_MAX_PIXELS {
        return Err(WallpaperError::TooManyPixels);
    }
    DECODE_CALLS.fetch_add(1, Ordering::SeqCst);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format.image_format());
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODE_MAX_ALLOC);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| WallpaperError::Corrupt)?;
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format.image_format()).map_err(|_| WallpaperError::Corrupt)?;
    Ok(Accepted { format, bytes: out.into_inner() })
}

/// Writes an accepted wallpaper as `<root>/wallpapers/<id>.<ext>`, through a temporary file and a rename.
///
/// # Errors
///
/// Returns the I/O error when the directory or the file cannot be written.
pub fn save(root: &Path, id: &str, accepted: &Accepted) -> std::io::Result<PathBuf> {
    let dir = root.join("wallpapers");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.{}", accepted.format.extension()));
    let tmp = dir.join(format!("{id}.tmp"));
    std::fs::write(&tmp, &accepted.bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// The stored file of wallpaper `id`, with its format, or `None` when `id` is not a UUID or no file exists.
///
/// The id is parsed as a UUID before it touches the file system, so no path separator or `..` can reach the path.
#[must_use]
pub fn find(root: &Path, id: &str) -> Option<(PathBuf, Format)> {
    let canonical = uuid::Uuid::parse_str(id).ok()?.as_hyphenated().to_string();
    [Format::Png, Format::Jpeg, Format::Webp].into_iter().find_map(|format| {
        let path = root.join("wallpapers").join(format!("{canonical}.{}", format.extension()));
        path.is_file().then_some((path, format))
    })
}
