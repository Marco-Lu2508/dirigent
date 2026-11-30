//! Client commands and the command envelope (protocol 7). Field names follow Prime's camelCase wire shapes.

use serde_json::{Map, Value, json};

/// A client command. Each variant maps to one `DaemonCommand` tag of protocol 7.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Command {
    /// `list`, optionally including inactive sessions.
    List {
        /// Include archived and inactive sessions.
        all: bool,
    },
    /// `roster_subscribe`: start receiving `roster_update` frames.
    RosterSubscribe,
    /// `roster_unsubscribe`.
    RosterUnsubscribe,
    /// `create`, starting a new session or reopening a saved one.
    Create(CreateCommand),
    /// `attach` to a running session, optionally resuming from a cursor.
    Attach(AttachCommand),
    /// `detach` from a session; the session keeps running.
    Detach {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `kill` a session; the worker stops and the file is archived.
    Kill {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `prompt` a session with user text.
    Prompt(PromptCommand),
    /// `steer` a running turn. With `require_busy`, the message is dropped when the session is idle.
    Steer {
        /// The worker id of the session.
        active_session_id: String,
        /// Message text.
        message: String,
        /// Only queue into a running turn.
        require_busy: bool,
    },
    /// `abort` the running turn.
    Abort {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `get_state`: the connection state of a session.
    GetState {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `get_messages` for a session (transcript page or the whole window).
    GetMessages {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `get_rlm_children`: the sub-agents of a session.
    GetRlmChildren {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `get_context_tree`: the usage tree of a session.
    GetContextTree {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `get_session_stats`: message and token counts of a session.
    GetSessionStats {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `cancel_rlm_child` for one sub-agent.
    CancelRlmChild {
        /// The worker id of the parent session.
        active_session_id: String,
        /// The child id.
        child_id: String,
    },
    /// `delete_rlm_subagent` for one sub-agent.
    DeleteRlmSubagent {
        /// The worker id of the parent session.
        active_session_id: String,
        /// The child id.
        child_id: String,
    },
    /// `set_model`.
    SetModel {
        /// The worker id of the session.
        active_session_id: String,
        /// Provider id.
        provider: String,
        /// Model id.
        model_id: String,
    },
    /// `set_thinking_level`.
    SetThinkingLevel {
        /// The worker id of the session.
        active_session_id: String,
        /// Level name, such as `high`.
        level: String,
    },
    /// `get_available_models`.
    GetAvailableModels {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `get_model_catalog` for a session.
    GetModelCatalog {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `compact` the session, optionally with custom instructions.
    Compact {
        /// The worker id of the session.
        active_session_id: String,
        /// Optional extra instructions for the summary.
        custom_instructions: Option<String>,
    },
    /// `abort_compaction`.
    AbortCompaction {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `set_auto_compaction`.
    SetAutoCompaction {
        /// The worker id of the session.
        active_session_id: String,
        /// Whether automatic compaction runs.
        enabled: bool,
    },
    /// `refine` the session, or roll back a previous refinement.
    Refine {
        /// The worker id of the session.
        active_session_id: String,
        /// Optional instructions for the refinement.
        instructions: Option<String>,
        /// Roll back this refinement instead of starting one.
        rollback_id: Option<String>,
    },
    /// `heartbeat_get` for the session's heartbeat job.
    HeartbeatGet {
        /// The worker id of the session.
        active_session_id: String,
    },
    /// `heartbeat_set`, creating or replacing the session's heartbeat job.
    HeartbeatSet {
        /// The worker id of the session.
        active_session_id: String,
        /// Schedule expression, such as `every 1h`.
        schedule: String,
        /// Prompt sent on each run.
        prompt: String,
        /// `steer` or `follow_up`.
        delivery_mode: Option<String>,
    },
    /// `heartbeat_update` with an action (`pause`, `resume`, or anything else to clear).
    HeartbeatUpdate {
        /// The worker id of the session.
        active_session_id: String,
        /// Action name.
        action: String,
    },
    /// `heartbeats_list`, daemon-wide.
    HeartbeatsList,
    /// `heartbeat_manage` on a specific job.
    HeartbeatManage {
        /// The worker id of the session.
        active_session_id: String,
        /// Job id.
        job_id: String,
        /// `pause`, `resume` or `stop`.
        action: String,
    },
    /// `export_html`, writing the session to `outputPath` in the daemon's file system.
    ExportHtml {
        /// The worker id of the session.
        active_session_id: String,
        /// Target file path, or `None` for the daemon's default.
        output_path: Option<String>,
    },
    /// `export_jsonl`, writing the session to `outputPath` in the daemon's file system.
    ExportJsonl {
        /// The worker id of the session.
        active_session_id: String,
        /// Target file path, or `None` for the daemon's default.
        output_path: Option<String>,
    },
    /// `list_saved_sessions` for a working directory or a session directory.
    ListSavedSessions {
        /// Working directory filter.
        cwd: Option<String>,
        /// Session directory filter.
        session_dir: Option<String>,
        /// Page size.
        limit: Option<u64>,
        /// Cursor from a previous response.
        cursor: Option<String>,
    },
    /// `factory_activity` (only when the server advertises the capability).
    FactoryActivity {
        /// The worker id of the session.
        active_session_id: String,
        /// `overview`, `graph`, `status`, `watch`, `run`, `stop`, `resume` or `peek`.
        action: String,
        /// Run id for run-scoped actions.
        run_id: Option<String>,
        /// Spec id for run-scoped actions.
        spec_id: Option<String>,
        /// Timeout in milliseconds.
        timeout_ms: Option<u64>,
    },
    /// `get_rlm_max_depth_status`.
    GetRlmMaxDepthStatus {
        /// The worker id of the session.
        active_session_id: String,
    },
}

/// Payload of a `create` command.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CreateCommand {
    /// Config object (`cwd`, `sessionDir`, `provider`, `model`, `thinking`, `autonomous`, `script`).
    pub config: Option<Value>,
    /// Reopen this saved session file.
    pub session_path: Option<String>,
    /// Unique daemon-wide name. Never pass the Dirigent title here.
    pub name: Option<String>,
    /// `resident` or `client_owned`.
    pub lifecycle: Option<String>,
    /// Allowlisted environment variables for the worker.
    pub launch_env: Option<Vec<(String, String)>>,
}

/// Payload of an `attach` command.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AttachCommand {
    /// The worker id of the session.
    pub active_session_id: String,
    /// Client identifier.
    pub client_id: Option<String>,
    /// Client capabilities announced on attach.
    pub capabilities: Option<Vec<String>>,
    /// Resume cursor from a previous attach.
    pub resume_cursor: Option<Value>,
}

/// Payload of a `prompt` command.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PromptCommand {
    /// The worker id of the session.
    pub active_session_id: String,
    /// Prompt text.
    pub message: String,
    /// `steer` or `followUp`. Dirigent always sends `followUp`.
    pub streaming_behavior: Option<String>,
}

/// Builds the command envelope for `command`, the frame a client sends to the supervisor.
#[must_use]
pub fn envelope(id: &str, client_id: &str, command: &Command) -> Value {
    json!({
        "type": "command",
        "id": id,
        "protocol": { "name": super::PROTOCOL_NAME, "version": super::PROTOCOL_VERSION },
        "clientId": client_id,
        "command": command_value(command),
    })
}

/// The `command` object of an envelope: `{"type": "<snake_case>", ...camelCase fields}`.
#[must_use]
pub fn command_value(command: &Command) -> Value {
    let mut out = Map::new();
    let (ty, fields) = command_parts(command);
    out.insert("type".into(), Value::String(ty.into()));
    for (k, v) in fields {
        out.insert(k.into(), v);
    }
    Value::Object(out)
}

/// Splits a command into its wire tag and camelCase fields. Optional fields that are `None` are omitted.
fn command_parts(command: &Command) -> (&'static str, Vec<(&'static str, Value)>) {
    match command {
        Command::List { all } => ("list", vec![("all", json!(all))]),
        Command::RosterSubscribe => ("roster_subscribe", vec![]),
        Command::RosterUnsubscribe => ("roster_unsubscribe", vec![]),
        Command::Create(c) => ("create", create_fields(c)),
        Command::Attach(a) => ("attach", attach_fields(a)),
        Command::Detach { active_session_id } => ("detach", sid(active_session_id)),
        Command::Kill { active_session_id } => ("kill", sid(active_session_id)),
        Command::Prompt(p) => ("prompt", prompt_fields(p)),
        Command::Steer { active_session_id, message, require_busy } => (
            "steer",
            with(
                sid(active_session_id),
                &[("message", json!(message)), ("requireBusy", json!(require_busy))],
            ),
        ),
        Command::Abort { active_session_id } => ("abort", sid(active_session_id)),
        Command::GetState { active_session_id } => ("get_state", sid(active_session_id)),
        Command::GetMessages { active_session_id } => ("get_messages", sid(active_session_id)),
        Command::GetRlmChildren { active_session_id } => ("get_rlm_children", sid(active_session_id)),
        Command::GetContextTree { active_session_id } => ("get_context_tree", sid(active_session_id)),
        Command::GetSessionStats { active_session_id } => ("get_session_stats", sid(active_session_id)),
        Command::CancelRlmChild { active_session_id, child_id } => {
            ("cancel_rlm_child", with(sid(active_session_id), &[("childId", json!(child_id))]))
        }
        Command::DeleteRlmSubagent { active_session_id, child_id } => {
            ("delete_rlm_subagent", with(sid(active_session_id), &[("childId", json!(child_id))]))
        }
        Command::SetModel { active_session_id, provider, model_id } => (
            "set_model",
            with(sid(active_session_id), &[("provider", json!(provider)), ("modelId", json!(model_id))]),
        ),
        Command::SetThinkingLevel { active_session_id, level } => {
            ("set_thinking_level", with(sid(active_session_id), &[("level", json!(level))]))
        }
        Command::GetAvailableModels { active_session_id } => ("get_available_models", sid(active_session_id)),
        Command::GetModelCatalog { active_session_id } => ("get_model_catalog", sid(active_session_id)),
        Command::Compact { active_session_id, custom_instructions } => (
            "compact",
            with(sid(active_session_id), &opt("customInstructions", custom_instructions.as_ref())),
        ),
        Command::AbortCompaction { active_session_id } => ("abort_compaction", sid(active_session_id)),
        Command::SetAutoCompaction { active_session_id, enabled } => {
            ("set_auto_compaction", with(sid(active_session_id), &[("enabled", json!(enabled))]))
        }
        Command::Refine { active_session_id, instructions, rollback_id } => {
            let mut f = opt("instructions", instructions.as_ref());
            f.extend(opt("rollbackId", rollback_id.as_ref()));
            ("refine", with(sid(active_session_id), &f))
        }
        Command::HeartbeatGet { active_session_id } => ("heartbeat_get", sid(active_session_id)),
        Command::HeartbeatSet { active_session_id, schedule, prompt, delivery_mode } => {
            let mut f = vec![("schedule", json!(schedule)), ("prompt", json!(prompt))];
            f.extend(opt("deliveryMode", delivery_mode.as_ref()));
            ("heartbeat_set", with(sid(active_session_id), &f))
        }
        Command::HeartbeatUpdate { active_session_id, action } => {
            ("heartbeat_update", with(sid(active_session_id), &[("action", json!(action))]))
        }
        Command::HeartbeatsList => ("heartbeats_list", vec![]),
        Command::HeartbeatManage { active_session_id, job_id, action } => (
            "heartbeat_manage",
            with(sid(active_session_id), &[("jobId", json!(job_id)), ("action", json!(action))]),
        ),
        Command::ExportHtml { active_session_id, output_path } => {
            ("export_html", with(sid(active_session_id), &opt("outputPath", output_path.as_ref())))
        }
        Command::ExportJsonl { active_session_id, output_path } => {
            ("export_jsonl", with(sid(active_session_id), &opt("outputPath", output_path.as_ref())))
        }
        Command::ListSavedSessions { cwd, session_dir, limit, cursor } => {
            let mut f = opt("cwd", cwd.as_ref());
            f.extend(opt("sessionDir", session_dir.as_ref()));
            f.extend(limit.map(|l| ("limit", json!(l))));
            f.extend(opt("cursor", cursor.as_ref()));
            ("list_saved_sessions", f)
        }
        Command::FactoryActivity { active_session_id, action, run_id, spec_id, timeout_ms } => {
            let mut f = vec![("action", json!(action))];
            f.extend(opt("runId", run_id.as_ref()));
            f.extend(opt("specId", spec_id.as_ref()));
            f.extend(timeout_ms.map(|t| ("timeoutMs", json!(t))));
            ("factory_activity", with(sid(active_session_id), &f))
        }
        Command::GetRlmMaxDepthStatus { active_session_id } => {
            ("get_rlm_max_depth_status", sid(active_session_id))
        }
    }
}

fn sid(id: &str) -> Vec<(&'static str, Value)> {
    vec![("activeSessionId", json!(id))]
}

fn with(mut base: Vec<(&'static str, Value)>, extra: &[(&'static str, Value)]) -> Vec<(&'static str, Value)> {
    base.extend(extra.iter().cloned());
    base
}

fn opt(key: &'static str, value: Option<&String>) -> Vec<(&'static str, Value)> {
    value.map_or_else(Vec::new, |v| vec![(key, json!(v))])
}

fn create_fields(c: &CreateCommand) -> Vec<(&'static str, Value)> {
    let mut f = Vec::new();
    if let Some(config) = &c.config {
        f.push(("config", config.clone()));
    }
    f.extend(opt("sessionPath", c.session_path.as_ref()));
    f.extend(opt("name", c.name.as_ref()));
    f.extend(opt("lifecycle", c.lifecycle.as_ref()));
    if let Some(env) = &c.launch_env {
        let map: Map<String, Value> = env.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        f.push(("launchEnv", Value::Object(map)));
    }
    f
}

fn attach_fields(a: &AttachCommand) -> Vec<(&'static str, Value)> {
    let mut f = sid(&a.active_session_id);
    f.extend(opt("clientId", a.client_id.as_ref()));
    if let Some(caps) = &a.capabilities {
        f.push(("capabilities", json!(caps)));
    }
    if let Some(cursor) = &a.resume_cursor {
        f.push(("resumeCursor", cursor.clone()));
    }
    f
}

fn prompt_fields(p: &PromptCommand) -> Vec<(&'static str, Value)> {
    let mut f = sid(&p.active_session_id);
    f.push(("message", json!(p.message)));
    f.extend(opt("streamingBehavior", p.streaming_behavior.as_ref()));
    f
}
