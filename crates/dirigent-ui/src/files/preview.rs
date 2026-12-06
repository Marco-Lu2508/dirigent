//! Preview chooser and URL builders of the files browser. The chooser is pure: it maps a [`FileKind`] and the entry
//! name to what the UI shows. The server decides the kind; the name is only used to refuse SVG and non-raster images.

use std::fmt::Write as _;

use dirigent_types::FileKind;

/// Raster image extensions that may be shown inline (the server's allowlist, lower case).
const RASTER_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif"];

/// What the preview pane shows for one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preview {
    /// The editor, filled from `FILES_OPEN`.
    Editor,
    /// The sanitised Markdown view, filled from `FILES_MARKDOWN`.
    Markdown,
    /// An `<img>` of the preview URL, with `referrerpolicy="no-referrer"`.
    Image,
    /// An `<iframe sandbox>` of the preview URL.
    Pdf,
    /// The Office view, filled from `FILES_OFFICE`, with the download link.
    Office,
    /// A download link only: binary, too large, SVG and any non-raster image.
    DownloadOnly,
}

/// Chooses the preview of an entry from its server-decided `kind` and its `name`.
#[must_use]
pub fn choose(kind: FileKind, name: &str) -> Preview {
    match kind {
        FileKind::Text => Preview::Editor,
        FileKind::Markdown => Preview::Markdown,
        FileKind::Image if is_raster(name) => Preview::Image,
        FileKind::Image | FileKind::Binary | FileKind::TooLarge => Preview::DownloadOnly,
        FileKind::Pdf => Preview::Pdf,
        FileKind::Office => Preview::Office,
    }
}

/// `true` when the extension of `name` is a raster type that may be shown inline. SVG is never raster.
#[must_use]
pub fn is_raster(name: &str) -> bool {
    extension(name).is_some_and(|ext| RASTER_EXTS.contains(&ext.as_str()))
}

fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| ext.to_ascii_lowercase())
}

/// Percent-encodes `value` for a query string: every byte outside `A-Za-z0-9-_.~` becomes `%XX`, so `&`, `=`, `#`,
/// `/`, spaces and `%` in a file name cannot change the parameters.
#[must_use]
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// URL of `FILES_PREVIEW` for one file: `?root=&path=`, both encoded.
#[must_use]
pub fn preview_url(root: &str, path: &str) -> String {
    format!(
        "{}?root={}&path={}",
        dirigent_protocol::routes::FILES_PREVIEW,
        encode_query(root),
        encode_query(path)
    )
}

/// URL of `FILES_DOWNLOAD` for one file: `?root=&path=`, both encoded.
#[must_use]
pub fn download_url(root: &str, path: &str) -> String {
    format!(
        "{}?root={}&path={}",
        dirigent_protocol::routes::FILES_DOWNLOAD,
        encode_query(root),
        encode_query(path)
    )
}

/// Longest download name, in bytes. Matches the server's `MAX_NAME_BYTES`.
const MAX_NAME_BYTES: usize = 200;

/// Download name of an entry: only `[A-Za-z0-9._ -]` survive, every other character becomes `_`, at most 200 bytes.
/// The server sanitises the name again; this is the browser's own guard for the `download` attribute.
#[must_use]
pub fn download_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ' ' | '-') { c } else { '_' })
        .collect();
    if out.len() > MAX_NAME_BYTES {
        out.truncate(MAX_NAME_BYTES);
    }
    if out.trim_matches('.').is_empty() { "download".to_owned() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooser_maps_every_kind() {
        assert_eq!(choose(FileKind::Text, "a.rs"), Preview::Editor);
        assert_eq!(choose(FileKind::Markdown, "README.md"), Preview::Markdown);
        assert_eq!(choose(FileKind::Image, "logo.png"), Preview::Image);
        assert_eq!(choose(FileKind::Image, "photo.JPEG"), Preview::Image);
        assert_eq!(choose(FileKind::Pdf, "spec.pdf"), Preview::Pdf);
        assert_eq!(choose(FileKind::Office, "deck.pptx"), Preview::Office);
        assert_eq!(choose(FileKind::Binary, "blob.bin"), Preview::DownloadOnly);
        assert_eq!(choose(FileKind::TooLarge, "big.log"), Preview::DownloadOnly);
    }

    /// Acceptance test 3: an `.svg` entry arrives as `Binary` and never gets an `<img>`. Even if a kind of `Image`
    /// came with an SVG name, the chooser refuses it.
    #[test]
    fn svg_is_download_only_whatever_the_kind() {
        assert_eq!(choose(FileKind::Binary, "icon.svg"), Preview::DownloadOnly);
        assert_eq!(choose(FileKind::Image, "icon.svg"), Preview::DownloadOnly);
        assert_eq!(choose(FileKind::Image, "icon.SVGZ"), Preview::DownloadOnly);
        assert!(!is_raster("icon.svg"));
        assert!(!is_raster("no_extension"));
        assert!(!is_raster(".hidden"));
    }

    #[test]
    fn hostile_names_are_encoded_in_the_query() {
        let name = "a&b=c#d?e f%2e%2e/../x";
        let url = preview_url("ENG-01", name);
        let query = url.split_once('?').map_or("", |(_, q)| q);
        // Exactly two parameters: the separator `&` is the only raw one, and the name never adds a third.
        assert_eq!(query.matches('&').count(), 1);
        assert!(query.starts_with("root=ENG-01&path="));
        assert!(!query.contains('#') && !query.contains(' ') && !query.contains('?'));
        assert!(query.contains("%26b%3Dc%23d%3Fe%20f%252e%252e%2F..%2Fx"));
    }

    #[test]
    fn download_url_uses_the_download_route() {
        let url = download_url("ENG-01", "docs/a b.txt");
        assert_eq!(url, "/api/v1/files/download?root=ENG-01&path=docs%2Fa%20b.txt");
        assert!(preview_url("r", "x.png").starts_with("/api/v1/files/preview?"));
    }

    #[test]
    fn download_name_keeps_only_the_allowlist() {
        let name = download_name("we<ir>d\"\u{202e}.txt");
        assert!(name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ' ' | '-')));
        assert!(std::path::Path::new(&name).extension().is_some_and(|ext| ext == "txt"));
        assert!(download_name(&"a".repeat(500)).len() <= 200);
        assert_eq!(download_name("..."), "download");
    }
}
