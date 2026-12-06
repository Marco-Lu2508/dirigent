//! MCP server wire types (P4 PB17). A server entry names how to start a Model Context Protocol server and which secrets
//! it needs. Secret values never appear here: an entry carries only `secret://` references, resolved at spawn time.

use serde::{Deserialize, Serialize};

/// The prefix every secret reference starts with.
pub const SECRET_PREFIX: &str = "secret://";

/// A value that fails MCP validation. The message names the field and never repeats a secret value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct McpError(pub String);

/// How an MCP server is reached. Externally tagged: `{"stdio": {...}}` or `{"http": {...}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    /// A child process speaking over its standard streams.
    Stdio {
        /// Absolute path of the program; no shell is involved.
        command: String,
        /// Arguments, one per entry.
        args: Vec<String>,
        /// Working directory; `None` uses the project root.
        cwd: Option<String>,
    },
    /// A server reached over HTTP: `https`, or loopback `http`.
    Http {
        /// The endpoint URL.
        url: String,
    },
}

/// A reference to a secret held in the secret store, written as `secret://<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretRef(pub String);

impl SecretRef {
    /// Checks that the value is a `secret://` reference whose name is 1 to 64 lowercase letters, digits, `-` or `_`.
    /// The error never repeats the value.
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] when the value is not such a reference.
    pub fn validate(&self) -> Result<(), McpError> {
        let Some(name) = self.0.strip_prefix(SECRET_PREFIX) else {
            return Err(McpError("env_refs: a value must be a secret:// reference".to_owned()));
        };
        let well_formed = (1..=64).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
        if well_formed {
            Ok(())
        } else {
            Err(McpError("env_refs: the secret name must be 1 to 64 of a-z, 0-9, '-' or '_'".to_owned()))
        }
    }
}

/// One MCP server entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServer {
    /// Name, 1 to 64 characters of `a-z`, `0-9` and `-`.
    pub name: String,
    /// How to reach the server.
    pub transport: McpTransport,
    /// Secrets passed to the server as environment variables, by reference only.
    pub env_refs: Vec<SecretRef>,
}

impl McpServer {
    /// Checks the name and every secret reference.
    ///
    /// # Errors
    ///
    /// Returns [`McpError`] naming the first field that fails.
    pub fn validate(&self) -> Result<(), McpError> {
        let name_ok = (1..=64).contains(&self.name.len())
            && self.name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !name_ok {
            return Err(McpError("mcp server name: 1 to 64 characters of a-z, 0-9 and '-'".to_owned()));
        }
        for reference in &self.env_refs {
            reference.validate()?;
        }
        Ok(())
    }
}

/// An MCP server found in an agent's configuration file during a scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpScanHit {
    /// The agent whose file holds the entry.
    pub agent: String,
    /// The file the entry was read from.
    pub path: String,
    /// The entry.
    pub server: McpServer,
}

/// A server listed by a registry search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegistryHit {
    /// Name of the server in the registry.
    pub name: String,
    /// Short description.
    pub description: String,
    /// Where the server's source is published.
    pub source_url: String,
}
