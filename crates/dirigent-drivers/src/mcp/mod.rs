//! MCP server management (P4 PB17, CAP-02): scan an agent's MCP configuration, add and remove entries, and start a
//! server with secrets resolved at the last moment.
//!
//! - [`scan`] reads each agent's config file from an allow-listed path below the home directory ([`config_rel_path`]);
//!   a path that resolves outside the home (a symlink) is skipped with a warning and never read.
//! - [`NewServer`] validates a request: stdio needs an absolute command (never a shell), http needs `https` or a
//!   loopback host, plain environment values are refused and the refusal never repeats them.
//! - [`add_entry`] and [`remove_entry`] edit the config as text: only the one entry's bytes change, every other byte
//!   stays, and the file is replaced atomically (temp file, then rename).
//! - [`spawn`] resolves each `secret://` reference through a [`SecretResolver`] when the process starts. A value is
//!   written nowhere: not the config, not a log, not an error.

mod config;
mod index;
mod scan;
mod span;
mod spawn;
mod validate;

use std::fmt;

use dirigent_types::SecretRef;
use zeroize::Zeroizing;

pub use self::config::{add_entry, entry_json, remove_entry};
pub use self::index::{Entry, Index, Status};
pub use self::scan::{REDACTED, Scan, scan};
pub use self::spawn::{McpProcess, SpawnOptions, spawn};
pub use self::validate::{NewServer, Preview, TransportKind, preview};

/// Largest config file that is read or rewritten, in bytes.
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
/// Most entries one config file contributes to a scan.
pub const MAX_SCAN_ENTRIES: usize = 1000;
/// Most arguments of one stdio server.
pub const MAX_ARGS: usize = 256;
/// Longest single argument, command or working directory, in bytes.
pub const MAX_ARG_BYTES: usize = 4096;
/// Largest total size of all arguments, in bytes.
pub const MAX_ARGS_TOTAL: usize = 64 * 1024;
/// Longest URL, in bytes.
pub const MAX_URL_BYTES: usize = 2048;
/// Most environment references of one server.
pub const MAX_ENV_REFS: usize = 64;
/// Most entries the Dirigent index holds.
pub const MAX_INDEX_ENTRIES: usize = 512;

/// Agents whose MCP configuration Dirigent edits, with the config file relative to the home directory. This list is
/// the allow-list: no other path is ever read or written.
pub const CONFIG_PATHS: &[(&str, &str)] = &[("acp", ".acp/mcp.json"), ("hermes", ".hermes/mcp.json")];

/// The allow-listed config path of `agent`, relative to the home directory; `None` for an unknown agent.
#[must_use]
pub fn config_rel_path(agent: &str) -> Option<&'static str> {
    CONFIG_PATHS.iter().find(|(name, _)| *name == agent).map(|(_, path)| *path)
}

/// Why an MCP operation failed. Messages are safe to show: they name a field or a key, never a value.
#[derive(Debug, thiserror::Error)]
pub enum McpError {
    /// The input is not acceptable.
    #[error("{0}")]
    Invalid(String),
    /// A server of that name already exists.
    #[error("an MCP server with this name already exists")]
    Duplicate,
    /// No such server.
    #[error("no such MCP server")]
    NotFound,
    /// The operation would leave the allowed area (a symlink out of the home directory).
    #[error("refused: {0}")]
    Refused(&'static str),
    /// The agent's config file cannot be edited as it is.
    #[error("the MCP configuration cannot be used: {0}")]
    Config(&'static str),
    /// A secret could not be resolved; the message names the variable, not the value.
    #[error("{0}")]
    Secret(String),
    /// The process could not be started.
    #[error("could not start the MCP server: {0}")]
    Spawn(String),
    /// A file operation failed.
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
}

/// A resolved secret value. `Debug` and `Display` print `<redacted>`; the bytes are wiped when it is dropped.
pub struct SecretValue(Zeroizing<Vec<u8>>);

impl SecretValue {
    /// Wraps the value.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// The value. Only a spawn reads it.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

impl fmt::Display for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Looks up the value behind a `secret://` reference. The server implements it with its secret store; this crate
/// never depends on a store.
pub trait SecretResolver: Send + Sync {
    /// Returns the value of `reference`. The error text must not contain a value.
    fn resolve(&self, reference: &SecretRef) -> Result<SecretValue, McpError>;
}
