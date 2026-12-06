//! Memory files of personal agents: `<data>/personal/<agent_id>/memory/mem-<uuid>.md`.
//!
//! The file name is generated here and never taken from input. Every directory component is checked with
//! `symlink_metadata` before use, so a symlink is refused rather than followed. Writes go to a temporary file in the
//! same directory and are renamed into place.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::MAX_BODY_BYTES;
use crate::SchedError;

const PREFIX: &str = "mem-";
const SUFFIX: &str = ".md";

/// A memory file read back from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryFile {
    /// File stem, `mem-<uuid>`.
    pub id: String,
    /// Full path of the file.
    pub path: PathBuf,
    /// UTF-8 content.
    pub body: String,
    /// Creation time from the `UUIDv7` timestamp, Unix milliseconds.
    pub created_ms: i64,
}

/// Result of [`list`]: the readable memories in creation order, and how many files were skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryList {
    /// Memories in `created_ms` order.
    pub memories: Vec<MemoryFile>,
    /// Files with a memory name that were not valid UTF-8 or had no valid timestamp.
    pub skipped: usize,
}

/// Writes `body` as a new memory file of `agent` under `data_root` and returns it.
///
/// # Errors
///
/// Fails with [`SchedError::InvalidPersonal`] for an invalid agent id or an oversized body,
/// [`SchedError::UnsafePath`] for a symlink or non-directory on the way, or [`SchedError::Io`] for a filesystem failure.
pub fn write(data_root: &Path, agent: &str, body: &str) -> Result<MemoryFile, SchedError> {
    validate_agent(agent)?;
    if body.len() > MAX_BODY_BYTES {
        return Err(SchedError::InvalidPersonal(format!("memory exceeds {MAX_BODY_BYTES} bytes")));
    }
    let dir = memory_dir(data_root, agent);
    ensure_chain(data_root, agent)?;

    let uuid = Uuid::now_v7();
    let id = format!("{PREFIX}{}", uuid.as_simple());
    let final_path = dir.join(format!("{id}{SUFFIX}"));
    let tmp_path = dir.join(format!(".tmp-{}", uuid.as_simple()));

    let result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp_path)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, &final_path)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp_path);
        return Err(SchedError::Io(e.to_string()));
    }
    Ok(MemoryFile { created_ms: created_ms(&uuid), id, path: final_path, body: body.to_owned() })
}

/// Lists the memories of `agent` under `data_root`. A missing directory is an empty list.
///
/// # Errors
///
/// Fails with [`SchedError::UnsafePath`] if the memory directory (or a component above it) is a symlink.
pub fn list(data_root: &Path, agent: &str) -> Result<MemoryList, SchedError> {
    validate_agent(agent)?;
    let dir = memory_dir(data_root, agent);
    if !is_existing_dir(&dir)? {
        return Ok(MemoryList { memories: Vec::new(), skipped: 0 });
    }
    let mut memories = Vec::new();
    let mut skipped = 0;
    let entries = fs::read_dir(&dir).map_err(|e| SchedError::Io(e.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|e| SchedError::Io(e.to_string()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_prefix(PREFIX).and_then(|s| s.strip_suffix(SUFFIX)) else { continue };
        let path = entry.path();
        let is_file = entry.file_type().map_err(|e| SchedError::Io(e.to_string()))?.is_file();
        if !is_file {
            continue;
        }
        let created = Uuid::try_parse(stem).ok().map(|u| created_ms(&u));
        let (Some(created_ms), Ok(bytes)) = (created, fs::read(&path)) else {
            skipped += 1;
            continue;
        };
        match String::from_utf8(bytes) {
            Ok(body) => memories.push(MemoryFile { id: format!("{PREFIX}{stem}"), path, body, created_ms }),
            Err(_) => skipped += 1,
        }
    }
    memories.sort_by(|a, b| a.created_ms.cmp(&b.created_ms).then_with(|| a.id.cmp(&b.id)));
    Ok(MemoryList { memories, skipped })
}

fn memory_dir(data_root: &Path, agent: &str) -> PathBuf {
    data_root.join("personal").join(agent).join("memory")
}

/// Refuses agent ids that could escape the personal directory.
fn validate_agent(agent: &str) -> Result<(), SchedError> {
    let ok = !agent.is_empty()
        && agent.len() <= 64
        && agent.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok { Ok(()) } else { Err(SchedError::InvalidPersonal("agent id is not a safe path component".into())) }
}

/// Creates `personal/<agent>/memory` below `data_root`, refusing any existing component that is not a real directory.
fn ensure_chain(data_root: &Path, agent: &str) -> Result<(), SchedError> {
    let personal = data_root.join("personal");
    let agent_dir = personal.join(agent);
    for dir in [personal.as_path(), agent_dir.as_path(), memory_dir(data_root, agent).as_path()] {
        if !is_existing_dir(dir)? {
            fs::create_dir(dir).map_err(|e| SchedError::Io(e.to_string()))?;
        }
    }
    Ok(())
}

/// `Ok(true)` for a real directory, `Ok(false)` if absent, an error for a symlink or anything else.
fn is_existing_dir(path: &Path) -> Result<bool, SchedError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(SchedError::UnsafePath(format!("{} is a symlink", path.display())))
        }
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(SchedError::UnsafePath(format!("{} is not a directory", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(SchedError::Io(e.to_string())),
    }
}

fn created_ms(uuid: &Uuid) -> i64 {
    uuid.get_timestamp().map_or(0, |t| {
        let (secs, nanos) = t.to_unix();
        i64::try_from(secs)
            .unwrap_or(i64::MAX)
            .saturating_mul(1000)
            .saturating_add(i64::from(nanos / 1_000_000))
    })
}
