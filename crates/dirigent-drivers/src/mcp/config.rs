//! The agent's MCP config file: locating it under the home directory (symlinks resolved, never outside), reading it
//! and rewriting it atomically.

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use dirigent_types::{McpServer, McpTransport};
use serde_json::{Map, Value, json};

use super::span::{delete_member, insert_member};
use super::{MAX_CONFIG_BYTES, McpError, config_rel_path};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Where an agent's config file is.
#[derive(Debug)]
pub(super) enum Located {
    /// The file exists; this is its canonical path, inside the home directory.
    File(PathBuf),
    /// The file does not exist; this is where it would be created (its parent is inside the home directory).
    Missing(PathBuf),
}

const OUTSIDE: &str = "the config file resolves outside the home directory";

/// Finds `rel` below `home`. The path is canonicalised and must stay under the canonical home directory: a symlink
/// that leaves it is [`McpError::Refused`] and its target is never opened.
pub(super) fn locate(home: &Path, rel: &str) -> Result<Located, McpError> {
    let home = home.canonicalize()?;
    let candidate = home.join(rel);
    match candidate.canonicalize() {
        Ok(resolved) => {
            if !resolved.starts_with(&home) {
                return Err(McpError::Refused(OUTSIDE));
            }
            if !fs::metadata(&resolved)?.is_file() {
                return Err(McpError::Config("the config path is not a regular file"));
            }
            Ok(Located::File(resolved))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if fs::symlink_metadata(&candidate).is_ok() {
                return Err(McpError::Config("the config path is a dangling symlink"));
            }
            // The nearest existing ancestor must be inside the home directory too.
            let mut ancestor = candidate.parent();
            while let Some(dir) = ancestor {
                match dir.canonicalize() {
                    Ok(resolved) if resolved.starts_with(&home) => return Ok(Located::Missing(candidate)),
                    Ok(_) => return Err(McpError::Refused(OUTSIDE)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => ancestor = dir.parent(),
                    Err(e) => return Err(e.into()),
                }
            }
            Err(McpError::Refused(OUTSIDE))
        }
        Err(e) => Err(e.into()),
    }
}

/// Reads a located config file, at most [`MAX_CONFIG_BYTES`].
pub(super) fn read_limited(path: &Path) -> Result<Vec<u8>, McpError> {
    if fs::metadata(path)?.len() > MAX_CONFIG_BYTES {
        return Err(McpError::Config("the config file is too large"));
    }
    Ok(fs::read(path)?)
}

/// Replaces `path` with `bytes`: a temporary file in the same directory, synced, then renamed over the original. The
/// original's permission bits are kept; a new file is private (0600). The temporary file is removed on failure.
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), McpError> {
    let dir = path.parent().ok_or(McpError::Config("the config path has no directory"))?;
    fs::create_dir_all(dir)?;
    let name = path.file_name().ok_or(McpError::Config("the config path has no file name"))?;
    let serial = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{}.dirigent-tmp-{}-{serial}", name.to_string_lossy(), std::process::id()));
    let mode = fs::metadata(path).map_or(0o600, |meta| meta.permissions().mode() & 0o777);
    let result = (|| {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(McpError::from)
}

/// The JSON of one config entry: references only, never a value. Compact, so it can be spliced into the file.
#[must_use]
pub fn entry_json(server: &McpServer) -> String {
    let mut object = Map::new();
    match &server.transport {
        McpTransport::Stdio { command, args, cwd } => {
            object.insert("command".to_owned(), json!(command));
            object.insert("args".to_owned(), json!(args));
            if let Some(cwd) = cwd {
                object.insert("cwd".to_owned(), json!(cwd));
            }
        }
        McpTransport::Http { url } => {
            object.insert("url".to_owned(), json!(url));
        }
    }
    if !server.env_refs.is_empty() {
        let env: Map<String, Value> =
            server.env_refs.iter().map(|(key, r)| (key.clone(), json!(r.0))).collect();
        object.insert("env".to_owned(), Value::Object(env));
    }
    Value::Object(object).to_string()
}

fn unknown_agent() -> McpError {
    McpError::Invalid("unknown agent".to_owned())
}

/// Adds `server` to the agent's config file below `home`; creates the file when it does not exist. Only the new
/// entry's bytes are added.
pub fn add_entry(home: &Path, agent: &str, server: &McpServer) -> Result<(), McpError> {
    server.validate().map_err(|e| McpError::Invalid(e.0))?;
    let rel = config_rel_path(agent).ok_or_else(unknown_agent)?;
    let entry = entry_json(server);
    match locate(home, rel)? {
        Located::File(path) => {
            let out = insert_member(&read_limited(&path)?, &server.name, &entry)?;
            write_atomic(&path, &out)
        }
        Located::Missing(path) => {
            let name = serde_json::to_string(&server.name).map_err(|_| McpError::Config("bad name"))?;
            write_atomic(&path, format!("{{\n  \"mcpServers\": {{{name}: {entry}}}\n}}\n").as_bytes())
        }
    }
}

/// Removes the entry `name` from the agent's config file below `home`. Every other byte of the file stays.
///
/// # Errors
///
/// [`McpError::NotFound`] when the file or the entry does not exist.
pub fn remove_entry(home: &Path, agent: &str, name: &str) -> Result<(), McpError> {
    let rel = config_rel_path(agent).ok_or_else(unknown_agent)?;
    let Located::File(path) = locate(home, rel)? else {
        return Err(McpError::NotFound);
    };
    let out = delete_member(&read_limited(&path)?, name)?;
    write_atomic(&path, &out)
}
