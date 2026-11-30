//! Read and control queries: state, messages, stats, children, model and
//! thinking level, compaction, refinement, exports and factory activity.

use serde_json::{Value, json};

use crate::handlers::{Reply, err};
use crate::lifecycle::summary;
use crate::state::{Session, Shared, lock, str_field};

/// Runs `f` on the named session, or answers `Unknown session`.
fn with_session(shared: &Shared, active: &str, f: impl FnOnce(&Session) -> Value) -> Reply {
    let st = lock(&shared.state);
    st.sessions.get(active).map_or_else(|| Err(err("Unknown session")), |s| Ok(f(s)))
}

/// `get_state`: the session summary plus the connection state fields.
pub fn get_state(shared: &Shared, command: &Value) -> Reply {
    with_session(shared, &str_field(command, "activeSessionId"), summary)
}

/// `get_messages`: the whole transcript, in order.
pub fn get_messages(shared: &Shared, command: &Value) -> Reply {
    with_session(shared, &str_field(command, "activeSessionId"), |s| json!({"messages": s.messages}))
}

/// `get_session_stats`: message counts and zeroed usage (the fake never calls a model).
pub fn session_stats(shared: &Shared, command: &Value) -> Reply {
    with_session(shared, &str_field(command, "activeSessionId"), |s| {
        let assistant =
            s.messages.iter().filter(|m| m.get("role").and_then(Value::as_str) == Some("assistant")).count();
        json!({
            "assistantMessages": assistant,
            "cost": 0.0,
            "sessionFile": format!("/agent/sessions/{}.jsonl", s.session_id),
            "sessionId": s.session_id,
            "tokens": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0},
            "userMessages": s.messages.len() - assistant,
        })
    })
}

/// `get_session_header`: the session header line.
pub fn session_header(shared: &Shared, command: &Value) -> Reply {
    with_session(shared, &str_field(command, "activeSessionId"), |s| {
        json!({"header": {
            "cwd": s.cwd, "id": s.session_id, "rlmDepth": 0,
            "timestamp": s.created, "type": "session", "version": 3,
        }})
    })
}

/// `get_rlm_children`: the scripted family members whose parent is this session.
pub fn rlm_children(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    with_session(shared, &active, |s| {
        let children: Vec<&Value> = shared
            .scenario
            .family
            .iter()
            .filter(|c| {
                c.get("parentId").and_then(Value::as_str) == Some(s.session_id.as_str())
                    || c.get("parentId").and_then(Value::as_str) == Some(active.as_str())
            })
            .collect();
        json!({"children": children, "eventSequence": s.sequence})
    })
}

/// `get_context_tree`: a root node with zeroed usage.
pub fn context_tree(shared: &Shared, command: &Value) -> Reply {
    with_session(shared, &str_field(command, "activeSessionId"), |s| {
        let usage = json!({"input": 0, "output": 0, "totalTokens": 0});
        json!({
            "id": "root", "label": s.name.clone().unwrap_or_else(|| s.session_id.clone()),
            "children": [], "ownUsage": usage, "totalUsage": usage,
        })
    })
}

/// `set_model`: refuses providers listed as unauthenticated in the scenario.
pub fn set_model(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let provider = str_field(command, "provider");
    let model = str_field(command, "modelId");
    if shared.scenario.unauthenticated_providers.contains(&provider) {
        return Err(json!({
            "error": "Model provider is not authenticated",
            "errorInfo": {"code": "model_provider_unauthenticated", "provider": provider},
        }));
    }
    {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(&active) else {
            return Err(err("Unknown session"));
        };
        s.model_id = Some(format!("{provider}/{model}"));
    }
    Ok(Value::Null)
}

/// `set_thinking_level`: stores the level and emits `thinking_level_changed`.
pub fn set_thinking(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let level = str_field(command, "level");
    {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(&active) else {
            return Err(err("Unknown session"));
        };
        s.thinking_level.clone_from(&level);
    }
    shared.emit_session(&active, json!({"type": "thinking_level_changed", "level": level}));
    Ok(Value::Null)
}

/// `compact`: emits `compaction_start` and `compaction_end`, then suspends queued input. With an active goal the
/// goal-continuation turn follows, as in Prime.
pub fn compact(shared: &std::sync::Arc<Shared>, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(&active) else {
            return Err(err("Unknown session"));
        };
        s.suspended = true;
    }
    shared.emit_session(&active, json!({"type": "compaction_start", "reason": "manual"}));
    shared.emit_session(
        &active,
        json!({"type": "compaction_end", "reason": "manual", "aborted": false, "willRetry": false}),
    );
    crate::turns::goal_continuation(shared, &active);
    Ok(json!({
        "summary": "fake summary", "firstKeptEntryId": "entry-0",
        "tokensBefore": 0, "details": null,
    }))
}

/// `cancel_rlm_child`, `delete_rlm_subagent` and `abort_compaction`: accepted for a known session.
pub fn session_ack(shared: &Shared, command: &Value) -> Reply {
    with_session(shared, &str_field(command, "activeSessionId"), |_| Value::Null)
}

/// `refine`: emits the refinement child row, then `refine_complete`.
pub fn refine(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    if !lock(&shared.state).sessions.contains_key(&active) {
        return Err(err("Unknown session"));
    }
    let id = format!("refine-{}", lock(&shared.state).next_counter());
    shared.emit_session(
        &active,
        json!({"type": "rlm_child_update", "child": {
            "id": id, "activeSessionId": active, "label": "refine",
            "status": "done", "durationMs": 0,
        }}),
    );
    shared.emit_session(
        &active,
        json!({"type": "refine_complete", "result": {
            "id": id, "summary": "refined", "rationale": "", "expectedOutcome": "",
            "appliedEdits": [],
        }}),
    );
    Ok(json!({"refinementChildSpawned": true, "rlmChildId": id}))
}

/// `export_jsonl` / `export_html`: writes a small file next to the socket and returns its path.
pub async fn export(shared: &Shared, command: &Value, ty: &str) -> Reply {
    let active = str_field(command, "activeSessionId");
    if !lock(&shared.state).sessions.contains_key(&active) {
        return Err(err("Unknown session"));
    }
    let (ext, body) = if ty == "export_html" {
        ("html", "<html><body>fake export</body></html>\n")
    } else {
        ("jsonl", "{\"type\":\"fake_export\"}\n")
    };
    let path = match command.get("outputPath").and_then(Value::as_str) {
        Some(path) => std::path::PathBuf::from(path),
        None => shared
            .socket
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(format!("export-{active}.{ext}")),
    };
    tokio::fs::write(&path, body).await.map_err(|e| err(&format!("export failed: {e}")))?;
    Ok(json!({"path": path.display().to_string()}))
}

/// `factory_activity`: refused unless the scenario announces the capability.
pub fn factory(shared: &Shared, command: &Value) -> Reply {
    if !shared.scenario.has_capability("factory_activity") {
        return Err(err("Unknown daemon command: factory_activity"));
    }
    match command.get("action").and_then(Value::as_str) {
        Some("overview") => Ok(json!({"runs": shared.scenario.factory_runs})),
        _ => Err(err("Kernel is not running")),
    }
}
