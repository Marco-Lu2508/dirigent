//! Auth and session controls for the fake agent, plus the `--login` mode.
//!
//! `--login` prints a login URL, reads one code from stdin and writes the agent's state file on success.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use agent_client_protocol::v1::schema::{
    AgentAuthCapabilities, AgentCapabilities, AuthMethod, AuthMethodAgent, AuthMethodTerminal, AvailableCommand,
    AvailableCommandInput, AvailableCommandsUpdate, ConfigOptionUpdate, ContentBlock, ContentChunk,
    LogoutCapabilities, NewSessionResponse, PromptCapabilities, SessionCapabilities, SessionConfigBoolean,
    SessionConfigGroupId, SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory,
    SessionConfigOptionValue, SessionConfigSelect, SessionConfigSelectGroup, SessionConfigSelectOption,
    SessionConfigSelectOptions, SessionId, SessionInfoUpdate, SessionMode, SessionModeState, SessionNotification,
    SessionResumeCapabilities, SessionUpdate, SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
    TextContent, UnstructuredCommandInput,
};
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::{Client, Error};
use serde::Deserialize;

use crate::agent::Shared;
use crate::scenario::{CommandSpec, ConfigKind, ConfigOptionSpec, HistoryEntry, HistoryRole, Scenario};
use crate::steps::{Vars, describe_blocks};

/// JSON-RPC code for "authentication required", used while `auth.required` is unmet.
pub const AUTH_REQUIRED_CODE: i32 = -32000;

/// The login URL printed in `--login` mode.
pub const LOGIN_URL: &str = "https://example.test/login?code=ABC123";

/// The one-time code the fake login accepts.
pub const VALID_CODE: &str = "ABC123";

/// Runs the login flow over the given reader and writer and returns the process exit code.
///
/// Exit code 0 means the code matched and `state_file` (when given) was written; 1 means it did not match.
///
/// # Errors
/// Returns an error if the URL cannot be written, the input cannot be read, or the state file cannot be written.
pub fn run(state_file: Option<&Path>, input: &mut impl BufRead, out: &mut impl Write) -> io::Result<i32> {
    writeln!(out, "Open {LOGIN_URL}")?;
    out.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    if line.trim() != VALID_CODE {
        return Ok(1);
    }
    if let Some(path) = state_file {
        std::fs::write(path, "authenticated\n")?;
    }
    Ok(0)
}

/// Authentication script: the methods `initialize` lists and the state an `authenticate` call writes.
#[derive(Debug, Clone, Deserialize)]
pub struct AuthSpec {
    /// Methods offered at `initialize`.
    #[serde(default)]
    pub methods: Vec<AuthMethodSpec>,
    /// When `true`, `session/new` and `prompt` fail with -32000 until `authenticate` succeeds.
    #[serde(default)]
    pub required: bool,
    /// File written by a successful `authenticate` (agent method) or `--login`.
    #[serde(default)]
    pub state_file: Option<PathBuf>,
    /// Advertises `agentCapabilities.auth.logout`.
    #[serde(default)]
    pub logout: bool,
    /// Number of prompt turns after which the authentication expires.
    #[serde(default)]
    pub expire_after_turns: Option<u64>,
}

/// One authentication method.
#[derive(Debug, Clone, Deserialize)]
pub struct AuthMethodSpec {
    /// Method id passed to `authenticate`.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// `agent` (authenticated by the agent) or `terminal` (run in a terminal by the client).
    #[serde(rename = "type")]
    pub kind: AuthKind,
    /// Arguments for a terminal method.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables for a terminal method.
    #[serde(default)]
    pub env: Vec<(String, String)>,
}

/// Kind of an authentication method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    /// Authenticated by the agent through `authenticate`.
    Agent,
    /// Run in a terminal by the client.
    Terminal,
}

/// Agent capabilities advertised at `initialize`, from the scenario's optional fields.
#[must_use]
pub fn agent_capabilities(scenario: &Scenario) -> AgentCapabilities {
    let caps = &scenario.capabilities;
    let mut prompt = PromptCapabilities::new();
    prompt = prompt.image(caps.image).embedded_context(caps.embedded_context);
    let mut out = AgentCapabilities::new().load_session(caps.load_session).prompt_capabilities(prompt);
    if caps.resume {
        out = out.session_capabilities(SessionCapabilities::new().resume(SessionResumeCapabilities::new()));
    }
    if scenario.auth.as_ref().is_some_and(|a| a.logout) {
        out = out.auth(AgentAuthCapabilities::new().logout(LogoutCapabilities::new()));
    }
    out
}

/// Methods listed at `initialize`; terminal methods only when the client asked for terminal auth.
#[must_use]
pub fn auth_methods(scenario: &Scenario, terminal_allowed: bool) -> Vec<AuthMethod> {
    let Some(auth) = scenario.auth.as_ref() else {
        return Vec::new();
    };
    auth.methods
        .iter()
        .filter_map(|m| match m.kind {
            AuthKind::Agent => Some(AuthMethod::Agent(AuthMethodAgent::new(m.id.clone(), m.name.clone()))),
            AuthKind::Terminal if terminal_allowed => {
                let env: HashMap<String, String> = m.env.iter().cloned().collect();
                Some(AuthMethod::Terminal(
                    AuthMethodTerminal::new(m.id.clone(), m.name.clone()).args(m.args.clone()).env(env),
                ))
            }
            AuthKind::Terminal => None,
        })
        .collect()
}

/// Checks an `authenticate` call. Returns the state file to write for an agent method.
///
/// # Errors
/// Returns `invalid_params` for an unknown method id or a terminal method.
pub fn authenticate(scenario: &Scenario, method_id: &str) -> Result<Option<PathBuf>, Error> {
    let method = scenario
        .auth
        .as_ref()
        .and_then(|a| a.methods.iter().find(|m| m.id == method_id).map(|m| (m, a)))
        .filter(|(m, _)| m.kind == AuthKind::Agent);
    match method {
        Some((_, auth)) => Ok(auth.state_file.clone()),
        None => Err(Error::invalid_params()),
    }
}

/// Fails with JSON-RPC `-32000` while the scenario requires authentication and none has happened.
///
/// # Errors
/// Returns the auth-required error when `auth.required` is set and `authenticate` has not succeeded.
pub fn require_auth(shared: &Shared) -> Result<(), Error> {
    let required = shared.scenario.auth.as_ref().is_some_and(|a| a.required);
    if required && !shared.authenticated.load(Ordering::Relaxed) {
        return Err(Error::new(AUTH_REQUIRED_CODE, "authentication required"));
    }
    Ok(())
}

/// Session state: current mode, config values as strings, and how the session started.
#[derive(Debug, Clone, Default)]
pub struct Session {
    /// Current mode id; empty when the scenario declares no modes.
    pub mode: String,
    /// Config option values in declared order; booleans are stored as `true` or `false`.
    pub values: Vec<(String, String)>,
    /// How the session started: `new`, `resume:<id>` or `load:<id>`.
    pub resumed: String,
    /// Working directory the session was created with.
    pub cwd: String,
}

impl Session {
    /// The stored value of config option `id`, if any.
    #[must_use]
    pub fn value(&self, id: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == id).map(|(_, v)| v.as_str())
    }
}

/// Builds the state a session starts with from the scenario's controls.
#[must_use]
pub fn new_session(scenario: &Scenario, resumed: &str, cwd: &str) -> Session {
    let controls = scenario.controls.as_ref();
    let mode = controls.and_then(|c| c.modes.as_ref()).map(|m| m.current.clone()).unwrap_or_default();
    let values = controls
        .map(|c| c.config_options.iter().map(|o| (o.id.clone(), value_string(&o.current))).collect())
        .unwrap_or_default();
    Session { mode, values, resumed: resumed.to_owned(), cwd: cwd.to_owned() }
}

fn value_string(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Applies a `session/set_config_option` request to the stored session state.
pub fn apply_config(session: &mut Session, req: &SetSessionConfigOptionRequest) {
    let new_value = match &req.value {
        SessionConfigOptionValue::Boolean { value } => value.to_string(),
        SessionConfigOptionValue::ValueId { value } => value.to_string(),
        _ => return,
    };
    let id = req.config_id.to_string();
    match session.values.iter_mut().find(|(k, _)| *k == id) {
        Some(slot) => slot.1 = new_value,
        None => session.values.push((id, new_value)),
    }
}

/// Builds the full config option list of a session, in declared order.
#[must_use]
pub fn build_options(scenario: &Scenario, session: &Session) -> Vec<SessionConfigOption> {
    let Some(controls) = scenario.controls.as_ref() else {
        return Vec::new();
    };
    controls.config_options.iter().map(|spec| build_option(spec, session)).collect()
}

fn build_option(spec: &ConfigOptionSpec, session: &Session) -> SessionConfigOption {
    let current = session.value(&spec.id).unwrap_or_default();
    let kind = match spec.kind {
        ConfigKind::Select => {
            let options = if spec.options.iter().any(|c| c.group.is_some()) {
                SessionConfigSelectOptions::Grouped(group_choices(spec))
            } else {
                SessionConfigSelectOptions::Ungrouped(
                    spec.options.iter().map(|c| SessionConfigSelectOption::new(c.value.clone(), c.name.clone())).collect(),
                )
            };
            SessionConfigKind::Select(SessionConfigSelect::new(current.to_owned(), options))
        }
        ConfigKind::Boolean => SessionConfigKind::Boolean(SessionConfigBoolean::new(current == "true")),
    };
    let mut option = SessionConfigOption::new(spec.id.clone(), spec.name.clone(), kind);
    if let Some(category) = &spec.category {
        option = option.category(category_of(category));
    }
    option
}

/// Groups select choices by their `group` id, keeping first-appearance order.
fn group_choices(spec: &ConfigOptionSpec) -> Vec<SessionConfigSelectGroup> {
    let mut groups: Vec<(String, Vec<SessionConfigSelectOption>)> = Vec::new();
    for choice in &spec.options {
        let group = choice.group.clone().unwrap_or_default();
        let option = SessionConfigSelectOption::new(choice.value.clone(), choice.name.clone());
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, list)) => list.push(option),
            None => groups.push((group, vec![option])),
        }
    }
    groups
        .into_iter()
        .map(|(group, list)| SessionConfigSelectGroup::new(SessionConfigGroupId::new(group.clone()), group, list))
        .collect()
}

fn category_of(category: &str) -> SessionConfigOptionCategory {
    match category {
        "mode" => SessionConfigOptionCategory::Mode,
        "model" => SessionConfigOptionCategory::Model,
        "model_config" => SessionConfigOptionCategory::ModelConfig,
        other => SessionConfigOptionCategory::Other(other.to_owned()),
    }
}

/// The `session/new` response: modes and config options when the scenario declares them.
#[must_use]
pub fn new_session_response(id: &str, session: &Session, scenario: &Scenario) -> NewSessionResponse {
    let mut response = NewSessionResponse::new(SessionId::new(id.to_owned()));
    if let Some(modes) = modes_state(scenario, session) {
        response = response.modes(modes);
    }
    let options = build_options(scenario, session);
    if !options.is_empty() {
        response = response.config_options(options);
    }
    response
}

fn modes_state(scenario: &Scenario, session: &Session) -> Option<SessionModeState> {
    let modes = scenario.controls.as_ref()?.modes.as_ref()?;
    let available = modes.available.iter().map(|id| SessionMode::new(id.clone(), id.clone())).collect();
    Some(SessionModeState::new(session.mode.clone(), available))
}

/// The `session/set_config_option` response: the full option list after the change.
#[must_use]
pub fn config_response(scenario: &Scenario, session: &Session) -> SetSessionConfigOptionResponse {
    SetSessionConfigOptionResponse::new(build_options(scenario, session))
}

/// Placeholder values for one turn: block description, session id, start mode and cwd.
#[must_use]
pub fn turn_vars(session: Option<&Session>, session_id: &str, blocks: &[ContentBlock]) -> Vars {
    Vars {
        blocks: describe_blocks(blocks),
        session: session_id.to_owned(),
        resumed: session.map(|s| s.resumed.clone()).unwrap_or_default(),
        cwd: session.map(|s| s.cwd.clone()).unwrap_or_default(),
    }
}

/// The `[model=<v> mode=<v> effort=<v>]` suffix for `echo_state_in_reply`.
#[must_use]
pub fn echo_suffix(scenario: &Scenario, session: &Session) -> Option<String> {
    let controls = scenario.controls.as_ref()?;
    if !controls.echo_state_in_reply {
        return None;
    }
    let value = |id: &str| session.value(id).unwrap_or_default().to_owned();
    Some(format!("[model={} mode={} effort={}]", value("model"), session.mode, value("effort")))
}

/// The `config_option_update` sent after each turn when `resend_every_turn` is set.
#[must_use]
pub fn state_update(scenario: &Scenario, session: &Session) -> Option<SessionUpdate> {
    let controls = scenario.controls.as_ref()?;
    if !controls.resend_every_turn {
        return None;
    }
    Some(SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(build_options(scenario, session))))
}

/// Sends the title and command list a session announces after it starts.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub fn announce(cx: &ConnectionTo<Client>, session_id: &SessionId, scenario: &Scenario, with_title: bool) -> Result<(), Error> {
    if with_title && let Some(title) = &scenario.title {
        let update = SessionUpdate::SessionInfoUpdate(SessionInfoUpdate::new().title(title.clone()));
        cx.send_notification(SessionNotification::new(session_id.clone(), update))?;
    }
    if !scenario.commands.is_empty() {
        let list = scenario.commands.iter().map(command).collect();
        let update = SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(list));
        cx.send_notification(SessionNotification::new(session_id.clone(), update))?;
    }
    Ok(())
}

fn command(spec: &CommandSpec) -> AvailableCommand {
    let mut out = AvailableCommand::new(spec.name.clone(), spec.description.clone());
    if let Some(hint) = &spec.input_hint {
        out = out.input(AvailableCommandInput::Unstructured(UnstructuredCommandInput::new(hint.clone())));
    }
    out
}

/// Sends one replayed history entry as a user or agent message chunk.
///
/// # Errors
/// Returns an error if the connection to the client fails.
pub fn replay_history(cx: &ConnectionTo<Client>, session_id: &SessionId, entry: &HistoryEntry) -> Result<(), Error> {
    let chunk = ContentChunk::new(ContentBlock::Text(TextContent::new(entry.text.clone())));
    let update = match entry.role {
        HistoryRole::User => SessionUpdate::UserMessageChunk(chunk),
        HistoryRole::Agent => SessionUpdate::AgentMessageChunk(chunk),
    };
    cx.send_notification(SessionNotification::new(session_id.clone(), update))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    #[test]
    fn valid_code_exits_zero_and_writes_state() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let mut input = io::Cursor::new(b"ABC123\n".to_vec());
        let mut out = Vec::new();
        assert_eq!(run(Some(&state), &mut input, &mut out).unwrap(), 0);
        assert!(state.exists());
        assert!(String::from_utf8(out).unwrap().contains("Open https://example.test/login?code=ABC123"));
    }

    #[test]
    fn wrong_code_exits_one_without_state() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state");
        let mut input = io::Cursor::new(b"WRONG\n".to_vec());
        let mut out = Vec::new();
        assert_eq!(run(Some(&state), &mut input, &mut out).unwrap(), 1);
        assert!(!state.exists());
    }
}
