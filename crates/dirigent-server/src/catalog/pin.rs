//! Agent version pins (PLAT-11, pinning half). A pinned version is stored in the agent's catalog state. While an agent is
//! pinned, an install of any other explicitly requested version is refused, and automatic update offers are not made.
//! Removing a pin needs the confirmation text `unpin <agent id>`.

use dirigent_protocol::api::ErrorCode;
use dirigent_types::AgentId;

use crate::error::HttpError;

/// Longest version string a pin or install may name.
pub const VERSION_LIMIT: usize = 64;

/// Why a pin request or an install was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogError {
    /// The version is neither a semver nor the catalog's form (digits first, then letters, digits and `.-+_`).
    InvalidVersion(String),
    /// The agent is pinned to `pinned`; the request named `requested`.
    PinnedVersion {
        /// The pinned version.
        pinned: String,
        /// The refused version.
        requested: String,
    },
    /// Removing the pin needs the confirmation text `unpin <agent id>`.
    UnpinNotConfirmed(String),
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidVersion(text) => write!(f, "{text:?} is not a valid version"),
            Self::PinnedVersion { pinned, requested } => {
                write!(f, "the agent is pinned to {pinned}; {requested} is refused")
            }
            Self::UnpinNotConfirmed(id) => write!(f, "removing the pin needs confirm equal to: unpin {id}"),
        }
    }
}

impl From<CatalogError> for HttpError {
    fn from(err: CatalogError) -> Self {
        let code = match err {
            CatalogError::PinnedVersion { .. } => ErrorCode::Conflict,
            CatalogError::InvalidVersion(_) | CatalogError::UnpinNotConfirmed(_) => ErrorCode::BadRequest,
        };
        HttpError::new(code, err.to_string())
    }
}

/// Checks that `text` is a version a pin may name: it starts with a digit and holds only letters, digits and `.-+_`.
///
/// # Errors
///
/// [`CatalogError::InvalidVersion`] for an empty, overlong, or otherwise malformed string.
pub fn validate_version(text: &str) -> Result<(), CatalogError> {
    let starts_with_digit = text.chars().next().is_some_and(|c| c.is_ascii_digit());
    let allowed = text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'));
    if starts_with_digit && allowed && text.len() <= VERSION_LIMIT {
        Ok(())
    } else {
        Err(CatalogError::InvalidVersion(text.to_owned()))
    }
}

/// Checks an install against the pin. Without a requested version the install takes the pinned one, so it passes.
///
/// # Errors
///
/// [`CatalogError::PinnedVersion`] when the agent is pinned and a different version is requested.
pub fn check_install(pinned: Option<&str>, requested: Option<&str>) -> Result<(), CatalogError> {
    match (pinned, requested) {
        (Some(pinned), Some(requested)) if pinned != requested => {
            Err(CatalogError::PinnedVersion { pinned: pinned.to_owned(), requested: requested.to_owned() })
        }
        _ => Ok(()),
    }
}

/// The confirmation text that removes the pin of `agent_id`.
#[must_use]
pub fn unpin_confirm_text(agent_id: &AgentId) -> String {
    format!("unpin {}", agent_id.as_str())
}

/// Checks that removing the pin of `agent_id` echoes its confirmation text.
///
/// # Errors
///
/// [`CatalogError::UnpinNotConfirmed`] when `confirm` is missing or wrong.
pub fn check_unpin(agent_id: &AgentId, confirm: Option<&str>) -> Result<(), CatalogError> {
    if confirm == Some(unpin_confirm_text(agent_id).as_str()) {
        Ok(())
    } else {
        Err(CatalogError::UnpinNotConfirmed(agent_id.as_str().to_owned()))
    }
}
