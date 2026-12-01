//! The record every install directory carries (`.dirigent-install.json`) and the helpers around it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use dirigent_types::catalog::{ChecksumState, InstallMethod};
use dirigent_types::ids::AgentId;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::install_error::InstallError;
use crate::layout::RECORD_FILE;

/// The managed runtime an install was made with. The launch puts its `bin_dir` first on `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeUsed {
    /// `node` or `uv`.
    pub id: String,
    /// Its version.
    pub version: String,
    /// Directory holding its programs.
    pub bin_dir: PathBuf,
}

/// One installed version of an agent: what `.dirigent-install.json` stores, plus where it lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledRecord {
    /// The agent.
    pub agent_id: AgentId,
    /// The installed version, as the install method reports it.
    pub version: String,
    /// Platform key of the install directory.
    pub platform: String,
    /// How it was installed.
    pub method: InstallMethod,
    /// The program: relative to the install directory, or absolute when it lives in the agent's `home` (scripts).
    pub program: String,
    /// sha256 of the install spec this record was made from.
    pub spec_digest: String,
    /// The managed runtime used, if any.
    #[serde(default)]
    pub runtime: Option<RuntimeUsed>,
    /// sha256 of the downloaded archive or script.
    #[serde(default)]
    pub sha256: Option<String>,
    /// The npm integrity that was verified.
    #[serde(default)]
    pub integrity: Option<String>,
    /// sha256 of `package-lock.json`, for repair and offline reinstall.
    #[serde(default)]
    pub lockfile_sha256: Option<String>,
    /// How the content was verified.
    pub checksum: ChecksumState,
    /// Bytes on disk.
    pub size_bytes: u64,
    /// Install time, milliseconds since the Unix epoch.
    pub installed_at_ms: i64,
    /// The install directory. Not stored; set when the record is read or created.
    #[serde(skip)]
    pub dir: PathBuf,
    /// True for the version `active.json` names. Not stored; set by [`crate::Installer::versions`].
    #[serde(skip)]
    pub active: bool,
}

impl InstalledRecord {
    /// The absolute path of the program.
    #[must_use]
    pub fn program_path(&self) -> PathBuf {
        let program = Path::new(&self.program);
        if program.is_absolute() { program.to_path_buf() } else { self.dir.join(program) }
    }
}

/// Reads the record of the install in `dir`. `None` when there is none or it does not parse.
#[must_use]
pub fn read_record(dir: &Path) -> Option<InstalledRecord> {
    let text = std::fs::read_to_string(dir.join(RECORD_FILE)).ok()?;
    let mut record: InstalledRecord = serde_json::from_str(&text).ok()?;
    record.dir = dir.to_path_buf();
    Some(record)
}

/// Writes the record into `dir` through a temp file and a rename.
///
/// # Errors
///
/// Returns [`InstallError::Io`] when the file cannot be written.
pub fn write_record(dir: &Path, record: &InstalledRecord) -> Result<(), InstallError> {
    let text = serde_json::to_string_pretty(record).map_err(|e| std::io::Error::other(e.to_string()))?;
    let temp = dir.join(format!("{RECORD_FILE}.tmp"));
    std::fs::write(&temp, text)?;
    std::fs::rename(temp, dir.join(RECORD_FILE))?;
    Ok(())
}

/// Lower-case hex of a sha256 digest of `data`.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Total size of the regular files below `dir`; symbolic links count as zero and are not followed.
#[must_use]
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .filter_map(Result::ok)
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => dir_size(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

/// A version text that is safe as a directory name: letters, digits and `._+-`; anything else becomes `_`.
#[must_use]
pub fn sanitize_version(text: &str) -> String {
    let clean: String =
        text.chars().map(|c| if c.is_ascii_alphanumeric() || "._+-".contains(c) { c } else { '_' }).collect();
    let clean = clean.trim_start_matches('.').to_owned();
    if clean.is_empty() { "unknown".to_owned() } else { clean }
}

/// The current time in milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}
