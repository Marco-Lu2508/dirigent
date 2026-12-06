//! Request and response bodies of the chat extras routes (`routes/chat.rs`). Every body derives `Debug, Clone,
//! PartialEq, Eq, Serialize, Deserialize`.

use dirigent_types::{Mention, QuickMessage, SessionId, ShareSummary};
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::SESSION_TAGS`]: the complete new tag set of a session. The server checks each tag
/// with `dirigent_types::Tag::new`; one invalid tag fails the whole request with 400.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagSet {
    /// The new tags. Duplicates are dropped by the server.
    pub tags: Vec<String>,
}

/// Response of [`crate::routes::QUICK_MESSAGES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickMessageList {
    /// All quick messages, ordered by title.
    pub messages: Vec<QuickMessage>,
}

/// Response of [`crate::routes::SESSION_MENTIONS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionList {
    /// The mentions that name the session, newest first.
    pub mentions: Vec<Mention>,
}

/// Response of [`crate::routes::MENTION_CANDIDATES`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionCandidates {
    /// Sessions whose title matches the prefix, at most the requested limit.
    pub candidates: Vec<SessionId>,
}

/// Response of [`crate::routes::SHARE_LIST`]. The tokens are never listed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareList {
    /// The share links of the session, newest first.
    pub shares: Vec<ShareSummary>,
}

/// Response of [`crate::routes::SESSION_IMPORT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportResult {
    /// The new read-only session built from the file.
    pub session_id: SessionId,
}
