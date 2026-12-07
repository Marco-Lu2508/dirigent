//! Where a task came from: the forge item it was made of (P4, PI14). Stored as JSON in `tasks.source`. The fields are
//! checked when the value is built and again when it is deserialised, so a stored source always has a usable URL.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::forge::{ForgeId, ForgeItemKind};

/// Longest accepted item URL, in bytes.
const URL_MAX: usize = 2048;

/// The forge item a task was made of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawForgeSource")]
pub struct ForgeSource {
    /// The configured forge the item lives on.
    pub forge: ForgeId,
    /// Whether the item is an issue or a pull request.
    pub kind: ForgeItemKind,
    /// Number of the item within its repository; at least 1.
    pub number: u64,
    /// Web address of the item: `http://` or `https://`, no whitespace or control characters, no user information.
    pub url: String,
}

/// The wire form of [`ForgeSource`], checked by [`ForgeSource::new`] when it is deserialised.
#[derive(Deserialize)]
struct RawForgeSource {
    forge: ForgeId,
    kind: ForgeItemKind,
    number: u64,
    url: String,
}

impl TryFrom<RawForgeSource> for ForgeSource {
    type Error = ForgeSourceError;

    fn try_from(raw: RawForgeSource) -> Result<Self, Self::Error> {
        Self::new(raw.forge, raw.kind, raw.number, raw.url)
    }
}

impl ForgeSource {
    /// Builds a source, checking the number and the URL.
    ///
    /// # Errors
    ///
    /// Returns [`ForgeSourceError::Number`] when `number` is 0 and [`ForgeSourceError::Url`] when the URL is not a usable
    /// `http` or `https` address.
    pub fn new(
        forge: ForgeId,
        kind: ForgeItemKind,
        number: u64,
        url: String,
    ) -> Result<Self, ForgeSourceError> {
        if number == 0 {
            return Err(ForgeSourceError::Number);
        }
        check_url(&url)?;
        Ok(Self { forge, kind, number, url })
    }
}

/// Checks a web address of a forge item.
fn check_url(url: &str) -> Result<(), ForgeSourceError> {
    let rest =
        url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).ok_or(ForgeSourceError::Url)?;
    let authority = rest.split('/').next().unwrap_or_default();
    let bad_char = url.chars().any(|c| c.is_control() || c.is_whitespace());
    if url.len() > URL_MAX || bad_char || authority.is_empty() || authority.contains('@') {
        return Err(ForgeSourceError::Url);
    }
    Ok(())
}

/// A forge source that breaks the rules of [`ForgeSource::new`]. The message is safe to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForgeSourceError {
    /// The item number is 0.
    Number,
    /// The URL is not a usable `http` or `https` address.
    Url,
}

impl fmt::Display for ForgeSourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number => f.write_str("forge source: the item number must be at least 1"),
            Self::Url => f.write_str("forge source: the item URL must be an http or https address"),
        }
    }
}

impl std::error::Error for ForgeSourceError {}
