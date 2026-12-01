//! Captures the agent's stderr. Every line is logged at debug level, and the last few are kept for failure reports.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use crate::shared::lock;

/// Number of trailing stderr lines kept for failure reports.
const KEPT_LINES: usize = 20;
/// Longest line kept. A longer line is cut, so one line cannot grow a failure report without bound.
const MAX_LINE_CHARS: usize = 512;

/// The most recent lines an agent process wrote to stderr.
#[derive(Debug, Default)]
pub(crate) struct StderrTail {
    lines: Mutex<VecDeque<String>>,
}

impl StderrTail {
    /// Keeps `line` (cut to `MAX_LINE_CHARS`) and drops the oldest line once `KEPT_LINES` are held.
    fn push(&self, line: &str) {
        let mut lines = lock(&self.lines);
        if lines.len() == KEPT_LINES {
            lines.pop_front();
        }
        lines.push_back(line.chars().take(MAX_LINE_CHARS).collect());
    }

    /// The kept lines joined with " | ", or an empty string when there are none.
    pub(crate) fn snapshot(&self) -> String {
        let lines = lock(&self.lines);
        lines.iter().map(String::as_str).collect::<Vec<_>>().join(" | ")
    }

    /// Appends the kept stderr lines to a failure reason. The reason is returned unchanged when there are none.
    pub(crate) fn annotate(&self, reason: String) -> String {
        let tail = self.snapshot();
        if tail.is_empty() { reason } else { format!("{reason}; last stderr: {tail}") }
    }
}

/// Reads the agent's stderr (a child's pipe or an attached stream) until it closes, logging and keeping every line.
pub(crate) async fn capture(stderr: impl AsyncRead + Unpin, tail: Arc<StderrTail>) {
    let mut reader = BufReader::new(stderr);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) => break,
            Ok(_) => {
                // Lossy decoding keeps the pipe drained even when the agent writes invalid UTF-8.
                let text = String::from_utf8_lossy(&buf);
                let line = text.trim_end_matches(['\n', '\r']);
                tracing::debug!(target: "dirigent_acp::agent_stderr", "{line}");
                tail.push(line);
            }
            Err(error) => {
                tracing::debug!(%error, "reading agent stderr failed");
                break;
            }
        }
    }
}
