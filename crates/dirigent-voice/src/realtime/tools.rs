//! The closed set of companion tools (P5 decision D10) and the host that runs them.

use async_trait::async_trait;
use serde_json::Value;

/// Longest `query` of `search_sessions`, in characters.
const QUERY_MAX_CHARS: usize = 200;
/// Longest id, in bytes.
const ID_MAX_BYTES: usize = 128;
/// Longest `prompt` of `start_task`, in bytes.
const PROMPT_MAX_BYTES: usize = 4000;

/// One call the model may make. Any other name is refused as [`ToolError::Unknown`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tool {
    /// Searches the session history.
    SearchSessions {
        /// The search text.
        query: String,
    },
    /// Reads the summary of one task.
    DiscussTask {
        /// The task.
        task_id: String,
    },
    /// Creates a task. Runs only after the user confirmed it in the UI.
    StartTask {
        /// The agent the user wants.
        agent_id: String,
        /// The instruction.
        prompt: String,
    },
}

/// Why a tool call was not run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolError {
    /// The name is not one of the three tools.
    Unknown,
    /// The arguments do not fit the tool.
    BadArgs,
    /// The tool ran and failed; the code is stable and safe to show.
    Failed(&'static str),
}

impl ToolError {
    /// The stable code sent to the browser.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unknown => "unknown_tool",
            Self::BadArgs => "bad_tool_args",
            Self::Failed(code) => code,
        }
    }
}

/// A string argument that is present, not blank and within `max` bytes.
fn text_arg(args: &Value, key: &str, max: usize) -> Result<String, ToolError> {
    let text = args.get(key).and_then(Value::as_str).ok_or(ToolError::BadArgs)?;
    if text.trim().is_empty() || text.len() > max {
        return Err(ToolError::BadArgs);
    }
    Ok(text.to_owned())
}

impl Tool {
    /// Parses a call of the model.
    ///
    /// # Errors
    /// [`ToolError::Unknown`] for a name outside the closed set, [`ToolError::BadArgs`] for bad arguments.
    pub fn parse(name: &str, args: &Value) -> Result<Self, ToolError> {
        match name {
            "search_sessions" => {
                let query = text_arg(args, "query", QUERY_MAX_CHARS * 4)?;
                if query.chars().count() > QUERY_MAX_CHARS {
                    return Err(ToolError::BadArgs);
                }
                Ok(Self::SearchSessions { query })
            }
            "discuss_task" => Ok(Self::DiscussTask { task_id: text_arg(args, "task_id", ID_MAX_BYTES)? }),
            "start_task" => Ok(Self::StartTask {
                agent_id: text_arg(args, "agent_id", ID_MAX_BYTES)?,
                prompt: text_arg(args, "prompt", PROMPT_MAX_BYTES)?,
            }),
            _ => Err(ToolError::Unknown),
        }
    }

    /// The tool's name as the model calls it.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::SearchSessions { .. } => "search_sessions",
            Self::DiscussTask { .. } => "discuss_task",
            Self::StartTask { .. } => "start_task",
        }
    }

    /// True when the user must confirm the call before it runs.
    #[must_use]
    pub const fn needs_confirm(&self) -> bool {
        matches!(self, Self::StartTask { .. })
    }
}

/// Runs the tools against the server. The host also writes the timeline entry of each call that ran.
#[async_trait]
pub trait ToolHost: Send + Sync {
    /// Runs one tool and returns what the model should hear.
    ///
    /// # Errors
    /// [`ToolError::Failed`] with a stable code.
    async fn execute(&self, tool: &Tool) -> Result<Value, ToolError>;
}
