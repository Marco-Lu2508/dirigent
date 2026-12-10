//! Pure logic of the skill packs section of the capabilities page (Dir8): the install and adopt form bodies for
//! `POST /api/v1/skills/packs` and `POST /api/v1/skills/adopt`, the confirmation texts and the route paths. No DOM
//! here; the view in `skills_section` and `tests/capabilities_skills_logic.rs` run it natively.
//!
//! The server (`dirigent-server/src/routes/skills.rs`) is the authority: an install reads `pack.toml` from a local
//! directory on the server's disk and copies its files under the target agent's skills root; adopt only records
//! files that are already there. Errors come back as fixed messages and no path of the data directory leaks.

use dirigent_protocol::routes;
use serde::{Deserialize, Serialize};

/// One installed pack as the list shows it (`GET /api/v1/skills/packs`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkillPackView {
    /// Index key `agent:name`; the id used by the remove and backup routes.
    pub id: String,
    /// Pack name.
    pub name: String,
    /// Pack version.
    pub version: String,
    /// Agent the pack is installed for.
    pub agent: String,
    /// Number of files the pack wrote.
    pub files: usize,
}

/// Response of `GET /api/v1/skills/packs`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkillPacksResponse {
    /// Installed packs, sorted by id.
    #[serde(default)]
    pub packs: Vec<SkillPackView>,
}

/// Response of `POST /api/v1/skills/packs/{id}/backup`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SkillBackupResponse {
    /// File name of the written archive.
    pub file: String,
}

/// Body of `POST /api/v1/skills/packs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillInstallBody {
    /// Absolute path of the pack directory on the server's disk.
    pub path: String,
    /// The agent to install for; `None` (omitted) means the manifest's own agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// Body of `POST /api/v1/skills/adopt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkillAdoptBody {
    /// Agent the skill belongs to.
    pub agent: String,
    /// Name to record the skill under.
    pub name: String,
    /// Version to record.
    pub version: String,
    /// Relative paths of the skill's files.
    pub files: Vec<String>,
}

/// Why a skill pack form is refused on the client; the server checks again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillDraftError {
    /// The install path is blank.
    InstallPathEmpty,
    /// Adopt without an agent.
    AdoptAgentMissing,
    /// Adopt without a name.
    AdoptNameEmpty,
    /// Adopt without a version.
    AdoptVersionEmpty,
    /// Adopt without any file line.
    AdoptFilesEmpty,
}

impl SkillDraftError {
    /// Inline message for the field.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::InstallPathEmpty => "Enter the pack directory on the server.",
            Self::AdoptAgentMissing => "Choose an agent.",
            Self::AdoptNameEmpty => "Enter the skill name to record.",
            Self::AdoptVersionEmpty => "Enter the version to record.",
            Self::AdoptFilesEmpty => "List at least one existing skill file.",
        }
    }
}

/// The file lines of the adopt form: one relative path per line, trimmed, blank lines dropped.
#[must_use]
pub fn parse_file_lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(ToOwned::to_owned).collect()
}

/// Builds the install body. A blank agent choice is omitted so the pack installs for its manifest agent.
///
/// # Errors
///
/// Returns [`SkillDraftError::InstallPathEmpty`] when the path is blank.
pub fn install_body(path: &str, agent: &str) -> Result<SkillInstallBody, SkillDraftError> {
    let path = path.trim();
    if path.is_empty() {
        return Err(SkillDraftError::InstallPathEmpty);
    }
    let agent = agent.trim();
    Ok(SkillInstallBody { path: path.to_owned(), agent: (!agent.is_empty()).then(|| agent.to_owned()) })
}

/// Builds the adopt body from the form fields.
///
/// # Errors
///
/// Returns the first [`SkillDraftError`] the form breaks: agent, name, version, then files.
pub fn adopt_body(
    agent: &str,
    name: &str,
    version: &str,
    files_text: &str,
) -> Result<SkillAdoptBody, SkillDraftError> {
    let agent = agent.trim();
    if agent.is_empty() {
        return Err(SkillDraftError::AdoptAgentMissing);
    }
    let name = name.trim();
    if name.is_empty() {
        return Err(SkillDraftError::AdoptNameEmpty);
    }
    let version = version.trim();
    if version.is_empty() {
        return Err(SkillDraftError::AdoptVersionEmpty);
    }
    let files = parse_file_lines(files_text);
    if files.is_empty() {
        return Err(SkillDraftError::AdoptFilesEmpty);
    }
    Ok(SkillAdoptBody { agent: agent.to_owned(), name: name.to_owned(), version: version.to_owned(), files })
}

/// Title of the remove confirmation dialog.
#[must_use]
pub fn delete_confirm_title(name: &str) -> String {
    format!("Remove skill pack {name}?")
}

/// Body of the remove confirmation dialog: exactly the files the index lists for the pack are removed.
#[must_use]
pub fn delete_confirm_body() -> &'static str {
    "This removes the files the pack installed. A backup made beforehand stays where it was written."
}

/// The feedback after a successful backup.
#[must_use]
pub fn backup_message(file: &str) -> String {
    format!("Backup written: {file}")
}

/// The empty-list text of the skill packs section.
#[must_use]
pub fn empty_text() -> &'static str {
    "No skill packs installed yet. Install one from a directory on the server, or adopt files that are already in place."
}

/// Path of the remove route of one pack.
#[must_use]
pub fn pack_path(id: &str) -> String {
    routes::SKILLS_PACK.replace("{id}", id)
}

/// Path of the backup route of one pack.
#[must_use]
pub fn pack_backup_path(id: &str) -> String {
    routes::SKILLS_PACK_BACKUP.replace("{id}", id)
}
