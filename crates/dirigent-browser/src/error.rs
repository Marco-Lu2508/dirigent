//! Typed errors of the browser service (P4 PB1).

use thiserror::Error;

/// Failure of a browser operation.
#[derive(Debug, Error)]
pub enum BrowserError {
    /// The `DevTools` connection failed, closed, or the browser returned an error. The text says why.
    #[error("CDP: {0}")]
    Cdp(String),
    /// No Chromium executable was found at the configured path.
    #[error("Chromium executable not found")]
    ChromiumMissing,
    /// The browser could not be started or its profile was refused. The text says why.
    #[error("launch: {0}")]
    Launch(String),
    /// A request got no response within the configured time.
    #[error("CDP request timed out")]
    Timeout,
}
