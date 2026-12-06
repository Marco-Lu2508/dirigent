//! Bodies of the browser routes (P4). Response types that already exist are named in the route docs instead.

use dirigent_types::{SessionId, TabId};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::BROWSER_TABS`]: the URL to open in a new tab of the caller's session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenTabRequest {
    /// Absolute `http` or `https` URL. A host outside the allow-list is refused with `Blocked`.
    pub url: String,
}

/// Response of [`crate::routes::BROWSER_TABS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenTabResponse {
    /// The new tab.
    pub tab: TabId,
}

/// Body of [`crate::routes::BROWSER_TAKEOVER`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverRequest {
    /// The session whose browser is taken over. For an agent-driven call it comes from the agent's session, never here.
    pub session: SessionId,
    /// `true` takes the browser over, `false` hands it back to the agent.
    pub on: bool,
}

/// Body of [`crate::routes::BROWSER_ANNOTATE`]: a box drawn over the page, in CSS pixels, with the user's note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotateRequest {
    /// Left edge of the box.
    pub x: f64,
    /// Top edge of the box.
    pub y: f64,
    /// Width of the box.
    pub w: f64,
    /// Height of the box.
    pub h: f64,
    /// The note, at most 2,000 characters.
    pub note: String,
    /// The agent session the annotation is meant for. It must exist; the annotation travels with the next prompt
    /// sent to this session.
    pub session_id: SessionId,
}
