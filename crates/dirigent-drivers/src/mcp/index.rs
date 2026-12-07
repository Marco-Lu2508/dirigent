//! Dirigent's own index of the MCP servers it manages: `<data_dir>/mcp/index.json`. It holds the entries (and so only
//! `secret://` references), never a resolved value.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use dirigent_types::McpServer;
use serde::{Deserialize, Serialize};

use super::{MAX_CONFIG_BYTES, MAX_INDEX_ENTRIES, McpError};

/// Where an entry stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Added, waiting for the user to confirm the preview. Nothing is written to the agent's config yet.
    Pending,
    /// Confirmed: written to the agent's config and started.
    Confirmed,
}

/// One managed server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Opaque identifier used by the confirm and remove routes.
    pub id: String,
    /// The agent whose config the entry belongs to.
    pub agent: String,
    /// Pending or confirmed.
    pub status: Status,
    /// The server definition.
    pub server: McpServer,
}

/// The index file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    /// Entries in the order they were added.
    #[serde(default)]
    pub servers: Vec<Entry>,
}

fn path_of(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp").join("index.json")
}

impl Index {
    /// Loads the index; a missing file is an empty index.
    pub fn load(data_dir: &Path) -> Result<Self, McpError> {
        let path = path_of(data_dir);
        match fs::metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.len() > MAX_CONFIG_BYTES => {
                return Err(McpError::Config("the index is too large"));
            }
            Ok(_) => {}
        }
        serde_json::from_slice(&fs::read(&path)?).map_err(|_| McpError::Config("the index is not valid"))
    }

    /// Writes the index atomically (temporary file, sync, rename).
    pub fn save(&self, data_dir: &Path) -> Result<(), McpError> {
        let path = path_of(data_dir);
        let dir = path.parent().unwrap_or(data_dir);
        fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("index.json.tmp-{}", std::process::id()));
        let text =
            serde_json::to_vec_pretty(self).map_err(|_| McpError::Config("the index cannot be written"))?;
        let result = (|| {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&text)?;
            file.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result.map_err(McpError::from)
    }

    /// Adds an entry, refusing a duplicate (agent, name) and an index that is full.
    pub fn insert(&mut self, entry: Entry) -> Result<(), McpError> {
        if self.servers.iter().any(|e| e.agent == entry.agent && e.server.name == entry.server.name) {
            return Err(McpError::Duplicate);
        }
        if self.servers.len() >= MAX_INDEX_ENTRIES {
            return Err(McpError::Invalid("too many MCP servers".to_owned()));
        }
        self.servers.push(entry);
        Ok(())
    }

    /// The entry with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.servers.iter().find(|e| e.id == id)
    }

    /// Removes and returns the entry with this id.
    pub fn take(&mut self, id: &str) -> Option<Entry> {
        let at = self.servers.iter().position(|e| e.id == id)?;
        Some(self.servers.remove(at))
    }
}
