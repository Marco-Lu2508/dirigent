//! Output of `dirigent ask` (D9): assistant text and the NDJSON event stream go to stdout, progress goes to stderr.
//! Stdout never carries progress, so a pipe receives exactly the answer (text mode) or the events (`--json`).

use std::io::{self, Write};

use dirigent_protocol::ws::ServerMessage;

/// The output mode of one command: text (`json == false`) or NDJSON (`json == true`).
pub struct Output {
    json: bool,
}

impl Output {
    /// Creates the mode for text or NDJSON output.
    #[must_use]
    pub fn new(json: bool) -> Self {
        Self { json }
    }

    /// Whether the output is NDJSON.
    #[must_use]
    pub fn is_json(&self) -> bool {
        self.json
    }

    /// Writes one piece of assistant text to stdout and flushes it.
    pub fn text(text: &str) -> io::Result<()> {
        let mut out = io::stdout().lock();
        out.write_all(text.as_bytes())?;
        out.flush()
    }

    /// Writes one progress line to stderr. Write errors on stderr are ignored: progress is advisory.
    pub fn progress(line: &str) {
        let _ = writeln!(io::stderr().lock(), "{line}");
    }

    /// Writes one server message as a single JSON line to stdout and flushes it.
    pub fn ndjson(msg: &ServerMessage) -> io::Result<()> {
        let line = serde_json::to_string(msg).map_err(io::Error::other)?;
        let mut out = io::stdout().lock();
        writeln!(out, "{line}")?;
        out.flush()
    }
}
