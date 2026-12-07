//! Projects: registered folders with saved setup and run scripts, and the runs of those scripts.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, ProjectId, ScriptId, ScriptRunId};
use crate::terminal::TerminalId;

/// What a project script is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptKind {
    /// Prepares the folder; at most one per project.
    Setup,
    /// Runs something; any number per project.
    Run,
}

/// A saved shell command line of a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectScript {
    /// Identifier.
    pub id: ScriptId,
    /// Setup or run.
    pub kind: ScriptKind,
    /// Name, unique within the project.
    pub name: String,
    /// The command line, run with `sh -c` in the project folder.
    pub command: String,
    /// Position in lists.
    #[serde(default)]
    pub sort_order: i64,
    /// Exit code of the last run, if it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit_code: Option<i32>,
}

/// A registered folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    /// Identifier.
    pub id: ProjectId,
    /// Name; defaults to the folder name.
    pub name: String,
    /// Canonical absolute path.
    pub path: String,
    /// Colour as `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Agent preselected for new sessions in this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_agent: Option<AgentId>,
    /// Position in lists.
    #[serde(default)]
    pub sort_order: i64,
    /// Saved scripts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<ProjectScript>,
    /// Registration time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
}

/// State of a script run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptRunStatus {
    /// Running.
    Running,
    /// Exited with code 0.
    Succeeded,
    /// Exited with another code or could not start.
    Failed,
    /// Stopped by the user.
    Stopped,
}

/// One run of a project script. Runs live in memory and do not survive a server restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRun {
    /// Identifier.
    pub id: ScriptRunId,
    /// The project.
    pub project_id: ProjectId,
    /// The script.
    pub script_id: ScriptId,
    /// The script's name when the run started.
    pub name: String,
    /// State.
    pub status: ScriptRunStatus,
    /// Start time, milliseconds since the Unix epoch.
    pub started_at_ms: i64,
    /// End time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<i64>,
    /// Exit code, once it exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Bytes of output produced so far (decoded text); the next chunk starts at this offset.
    pub output_len: u64,
    /// The server-side terminal the run executes in, while the server holds it. Any paired client may read it (stream
    /// and snapshot) but not write to it. Absent when the terminal could not be created, and for a run restored after
    /// a restart (runs are not persisted, so there is none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<TerminalId>,
}

/// A change of a script run, broadcast as `GlobalEvent::ScriptRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum ScriptRunEvent {
    /// A run started.
    Started(ScriptRun),
    /// A chunk of output; `offset` is the position of its first byte, so a client detects gaps.
    Output {
        /// The run.
        run_id: ScriptRunId,
        /// Offset of the chunk.
        offset: u64,
        /// The chunk, ANSI sequences kept.
        text: String,
    },
    /// A run ended.
    Ended(ScriptRun),
}
