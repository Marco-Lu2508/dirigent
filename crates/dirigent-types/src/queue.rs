//! The server-side message queue of a session.

use serde::{Deserialize, Serialize};

use crate::attachment::AttachmentMeta;
use crate::ids::QueueItemId;

/// A message waiting until the running turn ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedMessage {
    /// Identifier.
    pub id: QueueItemId,
    /// Text.
    pub text: String,
    /// Attachments sent with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentMeta>,
    /// When it was queued, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
}

/// A session's queue: sent in order, one item after each normally ended turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueState {
    /// Items in sending order.
    pub items: Vec<QueuedMessage>,
    /// True after a cancelled or failed turn (and after a server restart) until the user resumes the queue.
    pub paused: bool,
}

/// How a steered message reached the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerMode {
    /// Delivered into the running turn.
    Steered,
    /// The turn had ended, so it started a new turn like a prompt.
    SentAsPrompt,
}
