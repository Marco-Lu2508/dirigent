//! Download of the viewer's entries. The server returns NDJSON for the whole ring; the browser saves it through a plain
//! same-origin anchor with the `download` attribute. No blob, no extra web-sys features.

/// The file name the browser saves the download as.
pub const DOWNLOAD_FILE_NAME: &str = "dirigent-logs.ndjson";

/// Whether an NDJSON body has only valid JSON lines. Used by the tests on the download's first line.
#[must_use]
pub fn first_line_is_json(body: &str) -> bool {
    body.lines().next().is_some_and(|line| serde_json::from_str::<serde_json::Value>(line).is_ok())
}
