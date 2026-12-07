//! Wire types of the forge integrations (P4): forge kinds, references to items, the forge configuration and the
//! forge settings. No type here carries a token: the browser learns only `has_token`, and `ForgeConfig` has no token
//! field. Item summaries, check runs and merge outcomes live in `forge_items`.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

use crate::ids::ProjectId;
use crate::settings::SettingsError;

/// Default number of pages a list request fetches.
const DEFAULT_MAX_PAGES: u32 = 10;
/// Largest page count a forge configuration may set.
const MAX_PAGES_CAP: u32 = 50;
/// Default number of seconds between two polls of a forge.
const DEFAULT_POLL_SECS: u64 = 300;
/// Shortest allowed poll interval, in seconds.
const MIN_POLL_SECS: u64 = 60;
/// Longest allowed forge identifier, in characters.
const FORGE_ID_MAX: usize = 32;

/// Kind of forge. Wire form is `snake_case`, so `GitHub` is `git_hub` and `GitLab` is `git_lab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeKind {
    /// GitHub.com or GitHub Enterprise.
    GitHub,
    /// GitLab.
    GitLab,
    /// Gitea.
    Gitea,
    /// Forgejo.
    Forgejo,
}

/// Kind of a forge item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeItemKind {
    /// An issue.
    Issue,
    /// A pull request (a merge request on GitLab).
    Pull,
}

/// A reference to one issue or pull request of a repository on a configured forge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeRef {
    /// The configured forge.
    pub forge: ForgeId,
    /// Owner (user or organisation) of the repository.
    pub owner: String,
    /// Name of the repository.
    pub repo: String,
    /// Whether the item is an issue or a pull request.
    pub kind: ForgeItemKind,
    /// Number of the item within its repository.
    pub number: u64,
}

/// Identifier of a configured forge: 1 to 32 characters of `a`-`z`, `0`-`9` and `-`. The rule is checked when the
/// value is parsed and when it is deserialised, so an invalid identifier never reaches the server state.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ForgeId(String);

impl ForgeId {
    /// Parses and checks an identifier.
    ///
    /// # Errors
    ///
    /// Returns [`ForgeIdError`] when the value is empty, longer than 32 characters or has any other character.
    pub fn parse(value: &str) -> Result<Self, ForgeIdError> {
        let allowed = value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !allowed || value.is_empty() || value.len() > FORGE_ID_MAX {
            return Err(ForgeIdError);
        }
        Ok(Self(value.to_owned()))
    }

    /// The identifier as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ForgeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ForgeId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// A forge identifier that breaks the rule of [`ForgeId`]. The message is safe to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForgeIdError;

impl fmt::Display for ForgeIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("forge id: 1 to 32 characters of a-z, 0-9 and '-'")
    }
}

impl std::error::Error for ForgeIdError {}

/// One configured forge. The token is not part of this type: it is stored in the secret scope and the browser only
/// learns whether one exists through `has_token`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeConfig {
    /// Identifier of the forge, unique within the settings.
    pub id: ForgeId,
    /// Kind of forge.
    pub kind: ForgeKind,
    /// Base URL of the forge, for example `https://forge.example.test`. The server validates it before any request.
    pub base_url: String,
    /// Host names that may resolve to private addresses (exact host names, no wildcards).
    #[serde(default)]
    pub allow_private_hosts: Vec<String>,
    /// Allows `http://` to loopback addresses only; for local forges and tests.
    #[serde(default)]
    pub allow_insecure_loopback: bool,
    /// Pages fetched per list request, 1 to 50. Default 10.
    #[serde(default = "default_max_pages")]
    pub max_pages: u32,
    /// True when a token is stored for this forge. The token itself is never sent to the browser.
    #[serde(default)]
    pub has_token: bool,
}

const fn default_max_pages() -> u32 {
    DEFAULT_MAX_PAGES
}

/// Longest auto-pickup label, in characters.
pub const PICKUP_LABEL_MAX: usize = 100;

/// Opt-in auto-pickup rule of one forge (PI14). Issues of `forge` that carry `label` become tasks of `project`, but only
/// while `enabled` is true. Off by default: no rule, or a rule with `enabled` false, creates nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickupRule {
    /// The forge whose issues are picked up.
    pub forge: ForgeId,
    /// The project the new tasks belong to.
    pub project: ProjectId,
    /// The label an issue must carry; 1 to 100 characters.
    pub label: String,
    /// True when the rule is active.
    #[serde(default)]
    pub enabled: bool,
}

/// Forge integrations: the configured forges, the polling interval and the auto-pickup rules.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ForgeSettings {
    /// Configured forges.
    pub forges: Vec<ForgeConfig>,
    /// Seconds between two polls of a forge, 60 or more. Default 300.
    pub poll_interval_secs: u64,
    /// Auto-pickup rules; empty by default.
    pub pickup: Vec<PickupRule>,
}

impl Default for ForgeSettings {
    fn default() -> Self {
        Self { forges: Vec::new(), poll_interval_secs: DEFAULT_POLL_SECS, pickup: Vec::new() }
    }
}

impl ForgeSettings {
    /// Checks the poll interval (60 seconds or more), each forge's page count (1 to 50) and that no two forges share an
    /// identifier.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError`] naming the first value that is out of range or duplicated.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.poll_interval_secs < MIN_POLL_SECS {
            return Err(SettingsError(format!(
                "forge.poll_interval_secs: {} is below {MIN_POLL_SECS}",
                self.poll_interval_secs
            )));
        }
        for (index, rule) in self.pickup.iter().enumerate() {
            let len = rule.label.chars().count();
            if len == 0 || len > PICKUP_LABEL_MAX {
                return Err(SettingsError(format!(
                    "forge.pickup[{index}].label: must be 1 to {PICKUP_LABEL_MAX} characters"
                )));
            }
        }
        for (index, forge) in self.forges.iter().enumerate() {
            if !(1..=MAX_PAGES_CAP).contains(&forge.max_pages) {
                return Err(SettingsError(format!(
                    "forge.forges[{index}].max_pages: {} is outside 1..={MAX_PAGES_CAP}",
                    forge.max_pages
                )));
            }
            if self.forges[..index].iter().any(|other| other.id == forge.id) {
                return Err(SettingsError(format!(
                    "forge.forges[{index}].id: '{}' is already configured",
                    forge.id
                )));
            }
        }
        Ok(())
    }
}

/// An event of the forge service. JSON: `{"type": "updated", "data": {"forge": "<id>"}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ForgeEvent {
    /// The data of a forge changed; clients refetch the lists they show for it.
    Updated {
        /// The forge that changed.
        forge: ForgeId,
    },
}
