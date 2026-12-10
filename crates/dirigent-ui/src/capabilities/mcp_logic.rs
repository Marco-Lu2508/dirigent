//! Pure logic of the MCP servers section of the capabilities page (Dir8): the draft of the add/edit form, parsing
//! of the arguments and `secret://` reference lines, building of the `POST /api/v1/mcp/servers` body and the texts
//! of the confirmation dialogs. No DOM here; the view in `mcp_section` and `tests/capabilities_mcp_logic.rs` run
//! it natively.
//!
//! The server (`dirigent-server/src/routes/mcp`) is the authority: it validates the request again, stores the entry
//! as `pending` and answers with a preview of the exact command line and the secret variable *names*. Nothing is
//! written to an agent config until the user confirms, and this module never builds a body carrying a plain secret
//! value: an environment entry is accepted only as a `secret://` reference.

use std::collections::BTreeMap;

use dirigent_protocol::routes;
use dirigent_types::{McpScanHit, McpServer, McpTransport, SecretRef, valid_env_key};
use serde::Deserialize;

/// The preview of a server as the server sends it: the exact command line, the working directory and the names
/// (never the values) of the secret variables.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpPreviewView {
    /// The program followed by its arguments; empty for http.
    pub argv: Vec<String>,
    /// Working directory; absent for the project root or http.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Names of the environment variables set from secrets.
    #[serde(default)]
    pub env_keys: Vec<String>,
    /// `stdio` or `http`.
    pub transport: String,
    /// The endpoint, for http.
    #[serde(default)]
    pub url: Option<String>,
}

/// One managed server as the list shows it (`GET /api/v1/mcp/servers`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpServerView {
    /// Id for the confirm and remove routes.
    pub id: String,
    /// Agent whose config holds (or will hold) the entry.
    pub agent: String,
    /// `pending` or `confirmed`.
    pub status: String,
    /// What confirming would start.
    pub preview: McpPreviewView,
    /// The entry; secret references only.
    pub server: McpServer,
}

/// One config file the scan skipped, with the server's fixed reason text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpSkippedFile {
    /// The agent.
    pub agent: String,
    /// A fixed reason text.
    pub reason: String,
}

/// Response of `GET /api/v1/mcp/servers`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpListResponse {
    /// Servers found in the agents' own config files.
    #[serde(default)]
    pub scanned: Vec<McpScanHit>,
    /// Servers Dirigent manages.
    #[serde(default)]
    pub servers: Vec<McpServerView>,
    /// Config files that were skipped.
    #[serde(default)]
    pub skipped: Vec<McpSkippedFile>,
}

/// Response of `POST /api/v1/mcp/servers`: the stored pending entry and its preview.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct McpAddResponse {
    /// Id for the confirm and remove routes.
    pub id: String,
    /// Always `pending`.
    pub status: String,
    /// What the user confirms.
    pub preview: McpPreviewView,
}

/// The add/edit form as typed by the user. Arguments and secret references are one per line so the form stays a
/// plain text area; [`parse_args`] and [`parse_env_refs`] turn them into the request shape.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct McpDraft {
    /// Agent whose config receives the entry.
    pub agent: String,
    /// Server name.
    pub name: String,
    /// True for an http server, false for a stdio process.
    pub http: bool,
    /// Absolute program path (stdio).
    pub command: String,
    /// Arguments, one per line (stdio).
    pub args_text: String,
    /// Working directory (stdio); empty uses the project root.
    pub cwd: String,
    /// Endpoint URL (http).
    pub url: String,
    /// `NAME=secret://reference` lines.
    pub env_refs_text: String,
}

impl McpDraft {
    /// Fills the form from a stored entry so it can be edited (replace = remove + add; the server has no update
    /// route for MCP servers).
    #[must_use]
    pub fn from_entry(view: &McpServerView) -> Self {
        let mut draft = Self { agent: view.agent.clone(), name: view.server.name.clone(), ..Self::default() };
        match &view.server.transport {
            McpTransport::Stdio { command, args, cwd } => {
                draft.command.clone_from(command);
                draft.args_text = args.join("\n");
                draft.cwd = cwd.clone().unwrap_or_default();
            }
            McpTransport::Http { url } => {
                draft.http = true;
                draft.url.clone_from(url);
            }
        }
        draft.env_refs_text = view
            .server
            .env_refs
            .iter()
            .map(|(key, reference)| format!("{key}={}", reference.0))
            .collect::<Vec<_>>()
            .join("\n");
        draft
    }

    /// The stored entry a just-added preview stands for, so the discard action can reuse the delete dialog.
    #[must_use]
    pub fn pending_view(added: &McpAddResponse, draft: &Self) -> McpServerView {
        let env_refs = parse_env_refs(&draft.env_refs_text)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| (key, SecretRef(value)))
            .collect();
        let transport = if draft.http {
            McpTransport::Http { url: draft.url.trim().to_owned() }
        } else {
            McpTransport::Stdio {
                command: draft.command.trim().to_owned(),
                args: parse_args(&draft.args_text),
                cwd: (!draft.cwd.trim().is_empty()).then(|| draft.cwd.trim().to_owned()),
            }
        };
        McpServerView {
            id: added.id.clone(),
            agent: draft.agent.trim().to_owned(),
            status: added.status.clone(),
            preview: added.preview.clone(),
            server: McpServer { name: draft.name.trim().to_owned(), transport, env_refs },
        }
    }
}

/// Why an MCP draft is refused on the client. The server checks again; these mirror its rules so the form can
/// refuse junk before the round-trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpDraftError {
    /// No agent is chosen.
    AgentMissing,
    /// The name is not 1 to 64 characters of `a-z`, `0-9` and `-`.
    NameInvalid,
    /// A stdio server without a command.
    CommandMissing,
    /// The command is not an absolute path.
    CommandRelative,
    /// An http server without a URL.
    UrlMissing,
    /// A secret line without `=`.
    EnvLine(String),
    /// A secret line whose variable name is not a valid environment variable name.
    EnvKeyInvalid(String),
    /// A secret line whose value is not a `secret://` reference. Names the variable only.
    EnvRefInvalid(String),
}

impl McpDraftError {
    /// Inline message for the field.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::AgentMissing => "Choose an agent.".to_owned(),
            Self::NameInvalid => "The name must be 1 to 64 characters of a-z, 0-9 and '-'.".to_owned(),
            Self::CommandMissing => "Enter the program path for a stdio server.".to_owned(),
            Self::CommandRelative => "The command must be an absolute path.".to_owned(),
            Self::UrlMissing => "Enter the endpoint URL for an http server.".to_owned(),
            Self::EnvLine(line) => {
                format!("Each secret line must look like NAME=secret://your-name: {line}")
            }
            Self::EnvKeyInvalid(key) => {
                format!("'{key}' is not a valid environment variable name.")
            }
            Self::EnvRefInvalid(key) => {
                format!("The value for {key} must be a secret:// reference, not a plain value.")
            }
        }
    }
}

/// The arguments of the form: one per line, trimmed, blank lines dropped.
#[must_use]
pub fn parse_args(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|arg| !arg.is_empty()).map(ToOwned::to_owned).collect()
}

/// The secret references of the form: `NAME=secret://reference` lines. Blank lines are skipped; every other line
/// must name a valid variable and carry a reference the server's own validation accepts.
///
/// # Errors
///
/// Returns the first [`McpDraftError`] a line breaks.
pub fn parse_env_refs(text: &str) -> Result<BTreeMap<String, String>, McpDraftError> {
    let mut refs = BTreeMap::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let Some((key, value)) = line.split_once('=') else {
            return Err(McpDraftError::EnvLine(line.to_owned()));
        };
        let (key, value) = (key.trim(), value.trim());
        if !valid_env_key(key) {
            return Err(McpDraftError::EnvKeyInvalid(key.to_owned()));
        }
        if SecretRef(value.to_owned()).validate().is_err() {
            return Err(McpDraftError::EnvRefInvalid(key.to_owned()));
        }
        refs.insert(key.to_owned(), value.to_owned());
    }
    Ok(refs)
}

/// Checks the draft and builds the `POST /api/v1/mcp/servers` body in the server's `NewServer` shape. Only the
/// fields of the chosen transport are sent.
///
/// # Errors
///
/// Returns the first [`McpDraftError`] the draft breaks: agent, name, transport field, then secret lines.
pub fn new_server_body(draft: &McpDraft) -> Result<serde_json::Value, McpDraftError> {
    let agent = draft.agent.trim();
    if agent.is_empty() {
        return Err(McpDraftError::AgentMissing);
    }
    let name = draft.name.trim();
    let name_ok = (1..=64).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !name_ok {
        return Err(McpDraftError::NameInvalid);
    }
    let env_refs = parse_env_refs(&draft.env_refs_text)?;
    let mut object = serde_json::Map::new();
    object.insert("agent".to_owned(), serde_json::json!(agent));
    object.insert("name".to_owned(), serde_json::json!(name));
    object.insert("env_refs".to_owned(), serde_json::to_value(env_refs).unwrap_or_default());
    if draft.http {
        let url = draft.url.trim();
        if url.is_empty() {
            return Err(McpDraftError::UrlMissing);
        }
        object.insert("transport".to_owned(), serde_json::json!("http"));
        object.insert("url".to_owned(), serde_json::json!(url));
    } else {
        let command = draft.command.trim();
        if command.is_empty() {
            return Err(McpDraftError::CommandMissing);
        }
        if !command.starts_with('/') {
            return Err(McpDraftError::CommandRelative);
        }
        object.insert("transport".to_owned(), serde_json::json!("stdio"));
        object.insert("command".to_owned(), serde_json::json!(command));
        object.insert("args".to_owned(), serde_json::json!(parse_args(&draft.args_text)));
        let cwd = draft.cwd.trim();
        if !cwd.is_empty() {
            object.insert("cwd".to_owned(), serde_json::json!(cwd));
        }
    }
    Ok(serde_json::Value::Object(object))
}

/// True while an entry waits for its confirmation.
#[must_use]
pub fn is_pending(status: &str) -> bool {
    status == "pending"
}

/// The status of an entry as the list shows it.
#[must_use]
pub fn status_label(status: &str) -> String {
    match status {
        "pending" => "Pending — confirm to start".to_owned(),
        "confirmed" => "Confirmed".to_owned(),
        other => other.to_owned(),
    }
}

/// The preview lines the confirmation shows: transport, the exact command or endpoint, the working directory and
/// the secret variable names (never values).
#[must_use]
pub fn preview_lines(preview: &McpPreviewView) -> Vec<String> {
    let mut lines = vec![format!("Transport: {}", preview.transport)];
    if !preview.argv.is_empty() {
        lines.push(format!("$ {}", preview.argv.join(" ")));
    }
    if let Some(url) = &preview.url {
        lines.push(format!("Endpoint: {url}"));
    }
    if let Some(cwd) = &preview.cwd {
        lines.push(format!("Working directory: {cwd}"));
    }
    if preview.env_keys.is_empty() {
        lines.push("Secret variables: none".to_owned());
    } else {
        lines.push(format!("Secret variables (names only): {}", preview.env_keys.join(", ")));
    }
    lines
}

/// Title of the delete confirmation dialog.
#[must_use]
pub fn delete_confirm_title(name: &str) -> String {
    format!("Delete {name}?")
}

/// Body of the delete confirmation dialog, honest about whether anything was ever written to an agent config.
#[must_use]
pub fn delete_confirm_body(status: &str) -> &'static str {
    if is_pending(status) {
        "This removes the pending entry. Nothing has been written to the agent config yet."
    } else {
        "This stops the server and removes its entry from the agent config."
    }
}

/// Warning shown in the form while an existing entry is being replaced, or `None` for a fresh draft. Replacing is
/// remove + add because the server has no update route; the new entry starts pending again.
#[must_use]
pub fn editing_warning(status: &str) -> Option<&'static str> {
    match status {
        "pending" => {
            Some("Saving replaces the pending entry; the new entry must be confirmed again before it runs.")
        }
        "confirmed" => Some(
            "Replacing a confirmed server stops it and removes its config entry; the new entry must be \
             confirmed again before it runs.",
        ),
        _ => None,
    }
}

/// The agent choices of the form: every configured agent, available ones first, unavailable ones marked, as in
/// `personal::assistants_logic`.
#[must_use]
pub fn agent_choices<'a>(
    agents: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
) -> Vec<(String, String)> {
    let mut available = Vec::new();
    let mut unavailable = Vec::new();
    for (id, name, is_available) in agents {
        if is_available {
            available.push((id.to_owned(), name.to_owned()));
        } else {
            unavailable.push((id.to_owned(), format!("{name} (unavailable)")));
        }
    }
    available.extend(unavailable);
    available
}

/// The empty-list text of the managed servers, naming the scan separately so an empty managed list is not read
/// as "no MCP servers anywhere".
#[must_use]
pub fn empty_text() -> &'static str {
    "No servers managed by Dirigent yet. Servers found in the agents' own config files are listed below."
}

/// Path of the remove route of one managed server.
#[must_use]
pub fn server_path(id: &str) -> String {
    routes::MCP_SERVER.replace("{id}", id)
}

/// Path of the confirm route of one managed server.
#[must_use]
pub fn confirm_path(id: &str) -> String {
    routes::MCP_CONFIRM.replace("{id}", id)
}
