//! Auth and session controls for the fake agent, plus the `--login` mode.
//!
//! `--login` prints a login URL, reads one code from stdin and writes the agent's state file on success.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use agent_client_protocol::Error;
use agent_client_protocol::v1::schema::{
    AgentAuthCapabilities, AgentCapabilities, AuthMethod, AuthMethodAgent, AuthMethodTerminal,
    LogoutCapabilities, PromptCapabilities, SessionCapabilities, SessionResumeCapabilities,
};
use serde::Deserialize;

use crate::agent::Shared;
use crate::scenario::Scenario;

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
    let mut out = AgentCapabilities::new()
        .load_session(caps.load_session || scenario.load_replay.is_some())
        .prompt_capabilities(prompt);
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
/// An existing `state_file` (written by `authenticate` or `--login`) counts as authenticated.
///
/// # Errors
/// Returns the auth-required error when `auth.required` is set and `authenticate` has not succeeded.
pub fn require_auth(shared: &Shared) -> Result<(), Error> {
    let required = shared.scenario.auth.as_ref().is_some_and(|a| a.required);
    let stored =
        shared.scenario.auth.as_ref().and_then(|a| a.state_file.as_ref()).is_some_and(|p| p.exists());
    if required && !stored && !shared.authenticated.load(Ordering::Relaxed) {
        return Err(Error::new(AUTH_REQUIRED_CODE, "authentication required"));
    }
    Ok(())
}

/// Records the end of a prompt turn; once `expire_after_turns` turns have run, authentication expires and the
/// next `session/new` or `prompt` fails with -32000 again (this needs `required`).
pub fn finish_turn(shared: &Shared) {
    let Some(limit) = shared.scenario.auth.as_ref().and_then(|a| a.expire_after_turns) else {
        return;
    };
    if shared.turns.fetch_add(1, Ordering::Relaxed) + 1 >= limit {
        shared.authenticated.store(false, Ordering::Relaxed);
        if let Some(path) = shared.scenario.auth.as_ref().and_then(|a| a.state_file.as_ref()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Handles `logout`: forgets the sign-in and removes the state file.
///
/// # Errors
/// Returns `method_not_found` when the scenario does not advertise logout.
pub fn logout(shared: &Shared) -> Result<(), Error> {
    let Some(auth) = shared.scenario.auth.as_ref().filter(|a| a.logout) else {
        return Err(Error::method_not_found());
    };
    shared.authenticated.store(false, Ordering::Relaxed);
    if let Some(path) = &auth.state_file {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

/// Marks the agent authenticated, resets the turn counter and writes the state file, if any.
pub fn mark_authenticated(shared: &Shared, state_file: Option<PathBuf>) {
    shared.authenticated.store(true, Ordering::Relaxed);
    shared.turns.store(0, Ordering::Relaxed);
    if let Some(path) = state_file {
        let _ = std::fs::write(path, "authenticated\n");
    }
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
