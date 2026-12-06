//! Types of the chat extras (P2): quick messages, session tags, `@session` mentions, share links and the error of
//! a session import. serde only, so the server, the browser UI and the CLI share one wire form.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

use crate::extras::ExportFormat;
use crate::ids::{QuickMessageId, SessionId, ShareId};

/// A saved message the user can insert into the composer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickMessage {
    /// Identifier.
    pub id: QuickMessageId,
    /// Title shown in the list.
    pub title: String,
    /// Text inserted into the composer.
    pub body: String,
    /// Optional shortcut, unique among quick messages.
    pub shortcut: Option<String>,
    /// Creation time, Unix milliseconds.
    pub created_at_ms: i64,
    /// Time of the last change, Unix milliseconds.
    pub updated_at_ms: i64,
}

/// Body of creating a quick message; the server adds the identifier and the times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickMessageDraft {
    /// Title shown in the list.
    pub title: String,
    /// Text inserted into the composer.
    pub body: String,
    /// Optional shortcut, unique among quick messages.
    pub shortcut: Option<String>,
}

/// Partial change of a quick message. A missing field keeps its value. For `shortcut`, `Some(None)` clears the
/// shortcut and `Some(Some(text))` sets it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickMessagePatch {
    /// New title, if it changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// New body, if it changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// New shortcut: `None` leaves it, `Some(None)` clears it, `Some(Some(text))` sets it. The nested option is
    /// the three-state patch the wire form needs, so the lint is allowed here.
    #[allow(clippy::option_option)]
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<Option<String>>,
}

/// Reads a field that may be `null` as `Some(None)`; a missing field stays `None` through `serde(default)`.
#[allow(clippy::option_option)]
fn double_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// Why a string is not a valid [`Tag`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TagError {
    /// Empty or longer than 32 characters.
    #[error("a tag must be 1 to 32 characters")]
    Length,
    /// A character outside `a-z`, `0-9`, `_` and `-`.
    #[error("a tag may only contain a-z, 0-9, '_' and '-'")]
    Character,
}

/// A session tag: 1 to 32 characters from `a-z`, `0-9`, `_` and `-` (decision D2). The check runs in the
/// constructor and when the value is decoded, so no other path can build an invalid tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Tag(String);

impl Tag {
    /// Validates `value` and wraps it.
    ///
    /// # Errors
    /// [`TagError::Length`] when the length is outside 1..=32, [`TagError::Character`] for any other character.
    pub fn new(value: impl Into<String>) -> Result<Self, TagError> {
        let value = value.into();
        let length = value.chars().count();
        if !(1..=32).contains(&length) {
            return Err(TagError::Length);
        }
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-';
        if !value.chars().all(allowed) {
            return Err(TagError::Character);
        }
        Ok(Self(value))
    }

    /// The tag text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Tag {
    type Error = TagError;

    fn try_from(value: String) -> Result<Self, TagError> {
        Self::new(value)
    }
}

impl From<Tag> for String {
    fn from(tag: Tag) -> Self {
        tag.0
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The tags of one session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTags {
    /// The session.
    pub session: SessionId,
    /// Its tags.
    pub tags: Vec<Tag>,
}

/// How many sessions carry each tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagCounts {
    /// Tag and number of sessions with it, in tag order.
    pub counts: Vec<(Tag, u32)>,
}

/// A `@session` mention: one message of `from` that names `to`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mention {
    /// The session whose message mentions the other one.
    pub from: SessionId,
    /// The mentioned session.
    pub to: SessionId,
    /// Sequence number of the message that holds the mention.
    pub message_seq: u64,
    /// Creation time, Unix milliseconds.
    pub created_at_ms: i64,
}

fn default_expires_in_days() -> u8 {
    7
}

/// Body of creating a share link. The default lifetime is 7 days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareDraft {
    /// Days until the link expires: 1 to 30, checked by [`ShareDraft::validate`].
    #[serde(default = "default_expires_in_days")]
    pub expires_in_days: u8,
}

/// Why a [`ShareDraft`] is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ShareDraftError {
    /// The lifetime is outside 1 to 30 days.
    #[error("a share link must last 1 to 30 days")]
    ExpiryOutOfRange,
}

impl ShareDraft {
    /// Checks that the lifetime is 1 to 30 days.
    ///
    /// # Errors
    /// [`ShareDraftError::ExpiryOutOfRange`] when `expires_in_days` is outside 1..=30.
    pub fn validate(&self) -> Result<(), ShareDraftError> {
        if (1..=30).contains(&self.expires_in_days) { Ok(()) } else { Err(ShareDraftError::ExpiryOutOfRange) }
    }
}

/// Response of creating a share link. `token_once` is the only time the token is sent; the server keeps a hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareCreated {
    /// Identifier of the link, used to revoke it.
    pub id: ShareId,
    /// Public URL of the shared view.
    pub url: String,
    /// The secret token, shown once.
    pub token_once: String,
    /// Expiry time, Unix milliseconds.
    pub expires_at_ms: i64,
}

/// A share link without its token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareSummary {
    /// Identifier of the link.
    pub id: ShareId,
    /// Creation time, Unix milliseconds.
    pub created_at_ms: i64,
    /// Expiry time, Unix milliseconds.
    pub expires_at_ms: i64,
    /// Revocation time, Unix milliseconds; `None` while the link is active.
    pub revoked_at_ms: Option<i64>,
    /// Number of times the shared view was opened.
    pub views: u32,
}

/// Why a session file cannot be imported. The UI and the CLI show these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum ImportError {
    /// The file is not a Dirigent session envelope.
    #[error("the file is not a Dirigent session envelope")]
    NotEnvelope,
    /// The envelope has a version this build does not read.
    #[error("envelope version {0} is not supported")]
    UnsupportedVersion(u32),
    /// The format keeps too little to rebuild the session; only the envelope formats import.
    #[error("the {0:?} format cannot be imported without loss")]
    LossyFormat(ExportFormat),
    /// A line of the file does not parse.
    #[error("the file is malformed at line {line}")]
    Malformed {
        /// The first bad line, counted from 1.
        line: usize,
    },
    /// The file is larger than 64 MiB.
    #[error("the file is larger than 64 MiB")]
    TooLarge,
}
