//! Parser of the capabilities an ACP agent advertises in its `session/new` metadata (no extra process).
//!
//! Documented shape: the JSON object of the answer's `_meta`, either carrying the inventory directly under
//! `capabilities` or nested as `_meta.capabilities`:
//!
//! ```json
//! { "capabilities": { "skills": ["review", { "name": "fmt", "version": "1.2.0", "source": "pack", "enabled": false }],
//!                     "mcpServers": [{ "name": "fs" }] } }
//! ```
//!
//! Keys: `packages`, `plugins`, `extensions`, `skills`, `prompts`, `mcpServers` (or `mcp_servers`). Each value is an
//! array of names or objects with `name` and optionally `version` (string), `source` (string, default `acp`) and
//! `enabled` (boolean, default `true`). Entries of the wrong type are skipped. Missing `capabilities` is an empty
//! inventory: the agent advertises nothing.

use std::sync::{Arc, Mutex, PoisonError};

use dirigent_types::{Capability, CapabilityKind};
use futures::future::BoxFuture;
use serde_json::Value;

use super::text::{Collector, Parsed};
use super::{CapabilityError, InventorySource, MAX_CAPABILITIES, MAX_INPUT_BYTES, ParseError};

const KEYS: &[(&str, CapabilityKind)] = &[
    ("packages", CapabilityKind::Package),
    ("plugins", CapabilityKind::Plugin),
    ("extensions", CapabilityKind::Extension),
    ("skills", CapabilityKind::Skill),
    ("prompts", CapabilityKind::Prompt),
    ("mcpServers", CapabilityKind::McpServer),
    ("mcp_servers", CapabilityKind::McpServer),
];

fn add_entry(found: &mut Collector, kind: CapabilityKind, entry: &Value) {
    match entry {
        Value::String(name) => found.push(kind, name, None, "acp", true),
        Value::Object(map) => {
            let name = map.get("name").and_then(Value::as_str);
            let version = match map.get("version") {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(version)) => Ok(Some(version.as_str())),
                Some(_) => Err(()),
            };
            let source = match map.get("source") {
                None | Some(Value::Null) => Some("acp"),
                Some(value) => value.as_str(),
            };
            let enabled = match map.get("enabled") {
                None | Some(Value::Null) => Some(true),
                Some(value) => value.as_bool(),
            };
            match (name, version, source, enabled) {
                (Some(name), Ok(version), Some(source), Some(enabled)) => {
                    found.push(kind, name, version, source, enabled);
                }
                _ => found.skip(),
            }
        }
        _ => found.skip(),
    }
}

/// Parses the `session/new` metadata text of an ACP agent.
pub fn parse_acp(metadata: &str) -> Result<Parsed, ParseError> {
    if metadata.len() > MAX_INPUT_BYTES {
        return Err(ParseError::InputTooLarge);
    }
    let value: Value = serde_json::from_str(metadata).map_err(|_| ParseError::NotJson)?;
    let Value::Object(root) = &value else { return Err(ParseError::WrongShape) };
    let caps =
        root.get("capabilities").or_else(|| root.get("_meta").and_then(|meta| meta.get("capabilities")));
    let mut found = Collector::default();
    match caps {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => {
            for (key, kind) in KEYS {
                match map.get(*key) {
                    None | Some(Value::Null) => {}
                    Some(Value::Array(entries)) => {
                        for entry in entries.iter().take(MAX_CAPABILITIES * 2) {
                            if found.is_done() {
                                break;
                            }
                            add_entry(&mut found, *kind, entry);
                        }
                    }
                    Some(_) => return Err(ParseError::WrongShape),
                }
            }
        }
        Some(_) => return Err(ParseError::WrongShape),
    }
    Ok(found.finish())
}

/// The inventory source of an ACP agent: holds the `session/new` metadata text the driver saw last; no process runs.
#[derive(Debug, Clone, Default)]
pub struct AcpSource {
    metadata: Arc<Mutex<Option<String>>>,
}

impl AcpSource {
    /// A source that has seen no metadata yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the metadata of the newest `session/new` answer.
    pub fn set_metadata(&self, metadata: impl Into<String>) {
        *self.metadata.lock().unwrap_or_else(PoisonError::into_inner) = Some(metadata.into());
    }
}

impl InventorySource for AcpSource {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Capability>, CapabilityError>> {
        let metadata = self.metadata.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Box::pin(async move {
            let text = metadata
                .ok_or_else(|| CapabilityError::Unsupported("no session/new metadata seen yet".into()))?;
            parse_acp(&text)?.into_items()
        })
    }
}
