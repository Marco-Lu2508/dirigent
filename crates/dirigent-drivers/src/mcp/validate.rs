//! Validation of a new MCP server request and the preview the user confirms.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Component, Path};

use dirigent_types::{McpServer, McpTransport, SecretRef, valid_env_key};
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use super::{
    MAX_ARG_BYTES, MAX_ARGS, MAX_ARGS_TOTAL, MAX_ENV_REFS, MAX_URL_BYTES, McpError, config_rel_path,
};

/// Programs that interpret a command line: never started as an MCP server.
const SHELLS: &[&str] = &["sh", "bash", "dash", "zsh", "fish", "csh", "tcsh", "ksh", "ash", "busybox"];

/// Which transport a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    /// A child process on its standard streams.
    Stdio,
    /// A server reached over HTTP.
    Http,
}

/// Body of `POST /api/v1/mcp/servers`, before validation. A value in `env` or `env_refs` is accepted only when it is a
/// `secret://` reference; nothing else is kept or repeated.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewServer {
    /// Agent whose config receives the entry; defaults to `hermes`.
    #[serde(default = "default_agent")]
    pub agent: String,
    /// Server name.
    pub name: String,
    /// Transport.
    pub transport: TransportKind,
    /// Absolute program path (stdio).
    #[serde(default)]
    pub command: Option<String>,
    /// Arguments (stdio).
    #[serde(default)]
    pub args: Vec<String>,
    /// Absolute working directory (stdio).
    #[serde(default)]
    pub cwd: Option<String>,
    /// Endpoint (http).
    #[serde(default)]
    pub url: Option<String>,
    /// Environment variable name to `secret://name`.
    #[serde(default)]
    pub env_refs: BTreeMap<String, serde_json::Value>,
    /// Same meaning as `env_refs`; a value that is not a `secret://` reference is refused.
    #[serde(default)]
    pub env: BTreeMap<String, serde_json::Value>,
}

fn default_agent() -> String {
    "hermes".to_owned()
}

/// What the user confirms: the exact command line, where it runs and which variables it receives (names only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    /// The program followed by its arguments; empty for http.
    pub argv: Vec<String>,
    /// Working directory; `None` for the project root or http.
    pub cwd: Option<String>,
    /// Names of the environment variables that will be set from secrets.
    pub env_keys: Vec<String>,
    /// `stdio` or `http`.
    pub transport: TransportKind,
    /// The endpoint, for http.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

fn invalid(text: impl Into<String>) -> McpError {
    McpError::Invalid(text.into())
}

fn clean(field: &str, text: &str, max: usize) -> Result<(), McpError> {
    if text.len() > max {
        return Err(invalid(format!("{field} is too long")));
    }
    if text.chars().any(char::is_control) {
        return Err(invalid(format!("{field} must not contain control characters")));
    }
    Ok(())
}

fn check_stdio(command: &str, args: &[String], cwd: Option<&String>) -> Result<(), McpError> {
    clean("command", command, MAX_ARG_BYTES)?;
    if !command.starts_with('/') {
        return Err(invalid("command must be absolute"));
    }
    let path = Path::new(command);
    if path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err(invalid("command must not contain . or .. segments"));
    }
    let program = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if SHELLS.contains(&program) {
        return Err(invalid("command must not be a shell"));
    }
    if args.len() > MAX_ARGS {
        return Err(invalid("too many arguments"));
    }
    let mut total = 0usize;
    for arg in args {
        if arg.len() > MAX_ARG_BYTES {
            return Err(invalid("an argument is too long"));
        }
        if arg.contains('\0') {
            return Err(invalid("an argument must not contain a NUL byte"));
        }
        total += arg.len();
    }
    if total > MAX_ARGS_TOTAL {
        return Err(invalid("the arguments are too large"));
    }
    if let Some(cwd) = cwd {
        clean("cwd", cwd, MAX_ARG_BYTES)?;
        if !cwd.starts_with('/') {
            return Err(invalid("cwd must be absolute"));
        }
    }
    Ok(())
}

fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => IpAddr::V4(*ip).is_loopback(),
        Host::Ipv6(ip) => IpAddr::V6(*ip).is_loopback(),
    }
}

fn check_http(url: &str) -> Result<(), McpError> {
    clean("url", url, MAX_URL_BYTES)?;
    let parsed = Url::parse(url).map_err(|_| invalid("url is not valid"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(invalid("url must not contain credentials"));
    }
    let host = parsed.host().ok_or_else(|| invalid("url has no host"))?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" if is_loopback(&host) => Ok(()),
        _ => Err(invalid("url must use https or a loopback address")),
    }
}

/// Merges `env_refs` and `env` into references. A value that is not a `secret://` reference is refused by naming the
/// variable only.
fn collect_refs(
    refs: &BTreeMap<String, serde_json::Value>,
    env: &BTreeMap<String, serde_json::Value>,
) -> Result<BTreeMap<String, SecretRef>, McpError> {
    if refs.len() + env.len() > MAX_ENV_REFS {
        return Err(invalid("too many environment variables"));
    }
    let mut out = BTreeMap::new();
    for (key, value) in refs.iter().chain(env) {
        if !valid_env_key(key) {
            return Err(invalid("an environment variable name is not valid"));
        }
        if key.starts_with("DIRIGENT_") || key.starts_with("LD_") || key.starts_with("DYLD_") {
            return Err(invalid(format!("environment variable {key} is reserved")));
        }
        let reference = SecretRef(value.as_str().unwrap_or_default().to_owned());
        if reference.validate().is_err() {
            return Err(invalid(format!(
                "environment variable {key} must be a secret:// reference, not a value"
            )));
        }
        if out.insert(key.clone(), reference).is_some() {
            return Err(invalid(format!("environment variable {key} is given twice")));
        }
    }
    Ok(out)
}

impl NewServer {
    /// Validates the request and builds the server entry.
    ///
    /// # Errors
    ///
    /// [`McpError::Invalid`] naming the field. The text never repeats a value from the request.
    pub fn into_server(self) -> Result<McpServer, McpError> {
        let env_refs = collect_refs(&self.env_refs, &self.env)?;
        let transport = match self.transport {
            TransportKind::Stdio => {
                if self.url.is_some() {
                    return Err(invalid("url is only for http servers"));
                }
                let command = self.command.ok_or_else(|| invalid("command is required"))?;
                check_stdio(&command, &self.args, self.cwd.as_ref())?;
                McpTransport::Stdio { command, args: self.args, cwd: self.cwd }
            }
            TransportKind::Http => {
                if self.command.is_some() || !self.args.is_empty() || self.cwd.is_some() {
                    return Err(invalid("command, args and cwd are only for stdio servers"));
                }
                let url = self.url.ok_or_else(|| invalid("url is required"))?;
                check_http(&url)?;
                McpTransport::Http { url }
            }
        };
        let server = McpServer { name: self.name, transport, env_refs };
        server.validate().map_err(|e| invalid(e.0))?;
        if config_rel_path(&self.agent).is_none() {
            return Err(invalid("unknown agent"));
        }
        Ok(server)
    }
}

/// The preview of `server`: what the confirmation shows.
#[must_use]
pub fn preview(server: &McpServer) -> Preview {
    let env_keys = server.env_refs.keys().cloned().collect();
    match &server.transport {
        McpTransport::Stdio { command, args, cwd } => Preview {
            argv: std::iter::once(command.clone()).chain(args.iter().cloned()).collect(),
            cwd: cwd.clone(),
            env_keys,
            transport: TransportKind::Stdio,
            url: None,
        },
        McpTransport::Http { url } => Preview {
            argv: Vec::new(),
            cwd: None,
            env_keys,
            transport: TransportKind::Http,
            url: Some(url.clone()),
        },
    }
}
