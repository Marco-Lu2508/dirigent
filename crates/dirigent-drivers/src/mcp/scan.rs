//! Scan of the agents' MCP config files below the home directory.

use std::path::Path;

use dirigent_types::{McpScanHit, McpServer, McpTransport, SecretRef};
use serde_json::Value;

use super::config::{Located, locate, read_limited};
use super::{CONFIG_PATHS, MAX_ARG_BYTES, MAX_ARGS, MAX_SCAN_ENTRIES};

/// The shown value of an environment entry that is not a `secret://` reference. The real value is never carried.
pub const REDACTED: &str = "<redacted>";

/// What a scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// The servers found, with `env` values shown as references or `<redacted>`.
    pub hits: Vec<McpScanHit>,
    /// Config files that were skipped, as `(agent, reason)`. The reason is a fixed text.
    pub skipped: Vec<(String, String)>,
    /// Entries skipped because their shape or name is not usable.
    pub skipped_entries: usize,
}

/// Scans every allow-listed config file below `home`. A path that resolves outside `home` is skipped with a
/// warning and its target is never opened. A missing file is not an error.
#[must_use]
pub fn scan(home: &Path) -> Scan {
    let mut out = Scan::default();
    for (agent, rel) in CONFIG_PATHS {
        match locate(home, rel).and_then(|found| match found {
            Located::File(path) => read_limited(&path).map(Some),
            Located::Missing(_) => Ok(None),
        }) {
            Ok(Some(bytes)) => parse_into(agent, rel, &bytes, &mut out),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(agent = *agent, reason = %error, "MCP config skipped");
                out.skipped.push(((*agent).to_owned(), error.to_string()));
            }
        }
    }
    out
}

fn parse_into(agent: &str, rel: &str, bytes: &[u8], out: &mut Scan) {
    let Ok(Value::Object(top)) = serde_json::from_slice::<Value>(bytes) else {
        out.skipped.push((agent.to_owned(), "the file is not a JSON object".to_owned()));
        return;
    };
    let Some(Value::Object(servers)) = top.get("mcpServers") else { return };
    for (name, entry) in servers.iter().take(MAX_SCAN_ENTRIES) {
        match to_server(name, entry) {
            Some(server) => {
                out.hits.push(McpScanHit { agent: agent.to_owned(), path: rel.to_owned(), server });
            }
            None => out.skipped_entries += 1,
        }
    }
    out.skipped_entries += servers.len().saturating_sub(MAX_SCAN_ENTRIES);
}

fn short_string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).filter(|s| s.len() <= MAX_ARG_BYTES).map(str::to_owned)
}

fn to_server(name: &str, entry: &Value) -> Option<McpServer> {
    let name_ok = (1..=64).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    let object = entry.as_object().filter(|_| name_ok)?;
    let transport = if let Some(url) = short_string(object.get("url")) {
        McpTransport::Http { url }
    } else {
        let command = short_string(object.get("command"))?;
        let args = match object.get("args") {
            None => Vec::new(),
            Some(Value::Array(items)) if items.len() <= MAX_ARGS => {
                items.iter().map(|item| short_string(Some(item))).collect::<Option<Vec<_>>>()?
            }
            Some(_) => return None,
        };
        McpTransport::Stdio { command, args, cwd: short_string(object.get("cwd")) }
    };
    let mut env_refs = std::collections::BTreeMap::new();
    if let Some(Value::Object(env)) = object.get("env") {
        for (key, value) in env.iter().take(super::MAX_ENV_REFS) {
            if !dirigent_types::valid_env_key(key) {
                continue;
            }
            let shown = match value.as_str().map(|text| SecretRef(text.to_owned())) {
                Some(reference) if reference.validate().is_ok() => reference,
                _ => SecretRef(REDACTED.to_owned()),
            };
            env_refs.insert(key.clone(), shown);
        }
    }
    Some(McpServer { name: name.to_owned(), transport, env_refs })
}
