// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Where Cline keeps its sessions: the data directory, the two layouts and the file reading `ClineSource` shares.
//! Ported from Codeg's store reading (`src-tauri/src/parsers/cline.rs`, lines 296-461 and 888-901).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::records::{self, Msg};
use crate::env::SourceEnv;
use crate::error::HistoryError;
use crate::meta::{SourceLocation, SourceStamp};
use crate::scan::{file_stamp, scan_files};
use crate::source::ScanEntry;

/// The conversation file of a legacy (pre-3.x) task, `tasks/<id>/api_conversation_history.json`.
pub(super) const LEGACY_CONVERSATION: &str = "api_conversation_history.json";

/// The data directory by Cline's own rule: `CLINE_DATA_DIR`, else `CLINE_DIR/data`, else `~/.cline/data`.
/// Values are trimmed and an empty value counts as unset.
pub(super) fn data_dir_for(env: &SourceEnv) -> Option<PathBuf> {
    if let Some(dir) = trimmed_var(env, "CLINE_DATA_DIR") {
        return Some(env.expand_tilde(&dir));
    }
    if let Some(dir) = trimmed_var(env, "CLINE_DIR") {
        return Some(env.expand_tilde(&dir).join("data"));
    }
    env.home().map(|home| home.join(".cline").join("data"))
}

fn trimmed_var(env: &SourceEnv, key: &str) -> Option<OsString> {
    let text = env.var(key)?.to_str()?.trim();
    (!text.is_empty()).then(|| OsString::from(text))
}

/// The session id of a file: the name of its directory (version 3 and legacy alike).
pub(super) fn native_id(path: &Path) -> String {
    path.parent().and_then(Path::file_name).and_then(OsStr::to_str).unwrap_or_default().to_owned()
}

/// Whether `path` is `<data>/sessions/<id>/<id>.json`, the version 3 manifest.
pub(super) fn is_manifest(data: &Path, path: &Path) -> bool {
    let id = native_id(path);
    let file = path.file_name().and_then(OsStr::to_str);
    let Some(dir) = path.parent() else { return false };
    !id.is_empty()
        && dir.parent() == Some(data.join("sessions").as_path())
        && file == Some(format!("{id}.json").as_str())
}

/// Whether `path` is `<data>/tasks/<id>/api_conversation_history.json`, a legacy conversation.
pub(super) fn is_legacy(data: &Path, path: &Path) -> bool {
    path.parent().and_then(Path::parent) == Some(data.join("tasks").as_path())
        && path.file_name() == Some(OsStr::new(LEGACY_CONVERSATION))
}

/// The conversation file of a version 3 session: `<id>.messages.json` beside its manifest. Other
/// `*.messages.json` files in the directory belong to teammates and are not read.
pub(super) fn messages_path(manifest: &Path) -> PathBuf {
    let id = native_id(manifest);
    let dir = manifest.parent().unwrap_or_else(|| Path::new(""));
    dir.join(format!("{id}.messages.json"))
}

/// The stamp of a version 3 session: the manifest's and the messages file's, combined. A missing messages file
/// leaves the manifest's stamp as it is.
pub(super) fn with_messages(manifest: &Path, own: SourceStamp) -> SourceStamp {
    match file_stamp(&messages_path(manifest)) {
        Ok(messages) => SourceStamp {
            len: own.len.saturating_add(messages.len),
            modified_ms: own.modified_ms.max(messages.modified_ms),
        },
        Err(_) => own,
    }
}

/// Every session file of both layouts, with stamps. Sorted within each layout.
pub(super) fn scan(data: &Path) -> Result<Vec<ScanEntry>, HistoryError> {
    let mut entries = Vec::new();
    for mut entry in scan_files(&data.join("sessions"), 1, &|path| is_manifest(data, path))? {
        entry.stamp = with_messages(&entry.location.path, entry.stamp);
        entries.push(entry);
    }
    entries.extend(scan_files(&data.join("tasks"), 1, &|path| is_legacy(data, path))?);
    Ok(entries)
}

/// Maps a changed file to its session. Teammate files, the compaction sidecar and `taskHistory.json` (which
/// holds the titles of legacy tasks) map to `None`, so the registry rescans instead.
pub(super) fn locate(data: &Path, changed: &Path) -> Option<SourceLocation> {
    let relative = changed.strip_prefix(data).ok()?;
    let parts: Vec<&str> = relative.iter().map(OsStr::to_str).collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        ["sessions", id, file] if *file == format!("{id}.json") || *file == format!("{id}.messages.json") => {
            Some(SourceLocation::file(data.join("sessions").join(id).join(format!("{id}.json"))))
        }
        ["tasks", id, LEGACY_CONVERSATION] => {
            Some(SourceLocation::file(data.join("tasks").join(id).join(LEGACY_CONVERSATION)))
        }
        _ => None,
    }
}

/// The bytes of a file; `None` when it does not exist (a messages file may be missing).
pub(super) fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, HistoryError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(HistoryError::io(path, err)),
    }
}

/// Parses a whole JSON document. One that does not parse counts as one skipped record and reads as `null`.
pub(super) fn parse_value(bytes: &[u8], skipped: &mut u32) -> Value {
    serde_json::from_slice(bytes).unwrap_or_else(|_| {
        *skipped = skipped.saturating_add(1);
        Value::Null
    })
}

/// The messages of a conversation file, each with its position in the file's array (which keys its transcript
/// item ids). Entries that are not messages count as skipped. A missing file is an empty conversation.
pub(super) fn read_messages(
    path: &Path,
    legacy: bool,
    skipped: &mut u32,
) -> Result<Vec<(usize, Msg)>, HistoryError> {
    let Some(bytes) = read_bytes(path)? else { return Ok(Vec::new()) };
    let root = parse_value(&bytes, skipped);
    let Some(list) = root.as_array().or_else(|| root.get("messages").and_then(Value::as_array)) else {
        if !root.is_null() {
            *skipped = skipped.saturating_add(1);
        }
        return Ok(Vec::new());
    };
    let mut messages = Vec::new();
    for (index, item) in list.iter().enumerate() {
        match records::parse_msg(item, legacy) {
            Some(msg) => messages.push((index, msg)),
            None => *skipped = skipped.saturating_add(1),
        }
    }
    Ok(messages)
}

/// The `state/taskHistory.json` entry of a legacy task, which holds its title, cwd and model.
pub(super) fn legacy_entry(data: &Path, id: &str) -> Option<Value> {
    let bytes = read_bytes(&data.join("state").join("taskHistory.json")).ok()??;
    let history: Value = serde_json::from_slice(&bytes).ok()?;
    history.as_array()?.iter().find(|entry| entry.get("id").and_then(Value::as_str) == Some(id)).cloned()
}
