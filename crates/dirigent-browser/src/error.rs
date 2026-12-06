//! Typed errors of the browser service (P4 PB1).

use dirigent_types::TabId;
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
    /// The session already has `max_tabs_per_session` open or opening tabs.
    #[error("tab limit reached")]
    TabLimit,
    /// The host policy refused the URL. The text names the reason, never the URL.
    #[error("blocked URL: {0}")]
    BlockedUrl(String),
    /// The tab does not exist, or it belongs to another session.
    #[error("unknown tab {}", .0.as_str())]
    UnknownTab(TabId),
    /// The request broke a validation rule; nothing was sent to the browser.
    #[error("invalid request: {0}")]
    Invalid(String),
    /// The session already holds the maximum number of pending annotations.
    #[error("annotation limit reached")]
    AnnotationLimit,
    /// The user has taken over the session's browser, so the agent's action is refused.
    #[error("browser is taken over by the user")]
    TakenOver,
    /// The user sent input while the session's browser is not taken over.
    #[error("browser is not taken over")]
    NotTakenOver,
}
