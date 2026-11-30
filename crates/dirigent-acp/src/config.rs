//! Configuration for starting an agent session.

use std::path::PathBuf;

/// How to start the agent process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgentCommand {
    /// Executable to run.
    pub program: String,
    /// Arguments, passed unchanged.
    pub args: Vec<String>,
    /// Environment variables added to the inherited environment.
    pub env: Vec<(String, String)>,
    /// Inherited variables whose names start with one of these prefixes are removed before `env` is applied.
    pub env_remove_prefixes: Vec<String>,
}

/// What a session needs to start: the agent command and the directory it works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpSessionConfig {
    /// The agent process to start.
    pub command: AgentCommand,
    /// Working directory of the agent process. File access of the agent is confined to it.
    pub cwd: PathBuf,
}
