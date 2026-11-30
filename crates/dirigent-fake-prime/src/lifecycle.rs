#![allow(clippy::unnecessary_wraps, reason = "handlers share the Reply signature the dispatcher expects")]
//! Session lifecycle: `create`, `list`, `attach` (with replay status), `detach`,
//! `kill`, roster subscription and `list_saved_sessions`.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::conn::ConnState;
use crate::faults::close_session;
use crate::handlers::{Reply, err};
use crate::state::{ConnEvent, Session, Shared, lock, now_rfc3339};

/// Messages per snapshot window before Prime pages older history.
const SNAPSHOT_WINDOW: usize = 512;

/// The summary Prime returns for a session (`create`, `list`, roster rows).
pub fn summary(s: &Session) -> Value {
    json!({
        "activeSessionId": s.active_id,
        "id": s.active_id,
        "sessionId": s.session_id,
        "sessionFile": format!("/agent/sessions/{}.jsonl", s.session_id),
        "name": s.name,
        "cwd": s.cwd,
        "created": s.created,
        "lifecycle": s.lifecycle,
        "activity": if s.running { "working" } else { "idle" },
        "isStreaming": s.running,
        "isCompacting": false,
        "hasRunningSubagents": false,
        "hasRegisteredCronJob": false,
        "anthropicWarningShown": false,
        "attachedClients": 0,
        "rlmDepth": 0,
        "thinkingLevel": s.thinking_level,
        "firstMessage": first_message(s),
    })
}

/// The first user message, as Prime shows it, or `(no messages)`.
fn first_message(s: &Session) -> String {
    s.messages
        .iter()
        .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        .and_then(|m| m.get("content").and_then(Value::as_str))
        .unwrap_or("(no messages)")
        .to_string()
}

/// Roster status Prime uses for a session row.
fn roster_status(s: &Session) -> &'static str {
    if s.lifecycle == "archived" {
        "inactive"
    } else if s.running {
        "running"
    } else {
        "idle"
    }
}

/// `create`: starts a session with a new active id and session id. Reopening a file that a live session holds
/// is refused with `session_already_active`, naming that session.
pub fn create(shared: &Shared, command: &Value) -> Reply {
    if let Some(path) = command.get("sessionPath").and_then(Value::as_str) {
        let st = lock(&shared.state);
        let holder = st
            .sessions
            .values()
            .find(|s| s.lifecycle != "archived" && format!("/agent/sessions/{}.jsonl", s.session_id) == path);
        if let Some(s) = holder {
            return Err(json!({
                "error": "Session is already active",
                "errorInfo": {"code": "session_already_active", "sessionPath": path, "activeSessionId": s.active_id},
            }));
        }
    }
    let cwd = command.pointer("/config/cwd").and_then(Value::as_str).unwrap_or("/work").to_string();
    let name = command.get("name").and_then(Value::as_str).map(str::to_string);
    let lifecycle = command.get("lifecycle").and_then(Value::as_str).unwrap_or("resident");
    let lifecycle = if lifecycle == "draft" { "draft" } else { "live" };
    let mut st = lock(&shared.state);
    let n = st.next_counter();
    let active = format!("{n:012x}");
    let session = Session {
        active_id: active.clone(),
        session_id: format!("00000000-0000-7000-8000-{n:012x}"),
        name,
        cwd,
        lifecycle: lifecycle.to_string(),
        running: false,
        killed: false,
        generation: format!("gen{n:08x}"),
        sequence: 0,
        thinking_level: "off".to_string(),
        model_id: None,
        goal: None,
        messages: Vec::new(),
        turn_index: 0,
        family_emitted: false,
        suspended: false,
        turn_token: 0,
        queued: Vec::new(),
        created: now_rfc3339(),
    };
    let data = summary(&session);
    st.sessions.insert(active, session);
    Ok(data)
}

/// `list`: resident and live sessions, or every session with `all: true`.
pub fn list(shared: &Shared, command: &Value) -> Reply {
    let all = command.get("all").and_then(Value::as_bool).unwrap_or(false);
    let st = lock(&shared.state);
    let sessions: Vec<Value> =
        st.sessions.values().filter(|s| all || s.lifecycle != "archived").map(summary).collect();
    Ok(json!({ "sessions": sessions }))
}

/// Replay status for a resume cursor, by Prime's rules (`create_daemon_replay_info`).
fn replay_info(resume: Option<&Value>, s: &Session) -> Value {
    let to = json!({"generation": s.generation, "sequence": s.sequence});
    let Some(resume) = resume else {
        return json!({"status": "complete", "toSequence": s.sequence, "toCursor": to});
    };
    let seq = resume.get("sequence").and_then(Value::as_u64).unwrap_or(0);
    let generation = resume.get("generation").and_then(Value::as_str).unwrap_or("");
    let from = json!({"generation": generation, "sequence": seq});
    let unavailable = |reason: &str| {
        json!({
            "status": "unavailable", "reason": reason, "fromSequence": seq,
            "toSequence": s.sequence, "fromCursor": from, "toCursor": to,
        })
    };
    if generation != s.generation {
        return unavailable("event_generation_changed");
    }
    if seq > s.sequence {
        return unavailable("resume_cursor_ahead_of_session");
    }
    if seq == s.sequence {
        return json!({
            "status": "complete", "fromSequence": seq, "toSequence": s.sequence,
            "fromCursor": from, "toCursor": to,
        });
    }
    unavailable("event_replay_not_available")
}

/// `attach`: subscribes this connection to a session and returns its snapshot.
pub fn attach(shared: &Shared, conn: &mut ConnState, command: &Value) -> Reply {
    let active = command.get("activeSessionId").and_then(Value::as_str).unwrap_or_default();
    let st = lock(&shared.state);
    let Some(s) = st.sessions.get(active) else {
        return Err(err("Unknown session"));
    };
    conn.attached.insert(active.to_string());
    let replay = replay_info(command.get("resumeCursor"), s);
    let cursor = json!({"generation": s.generation, "sequence": s.sequence});
    let messages: Vec<Value> = s.messages.iter().rev().take(SNAPSHOT_WINDOW).rev().cloned().collect();
    let state = json!({
        "model": s.model_id, "thinkingLevel": s.thinking_level,
        "isStreaming": s.running, "isCompacting": false,
        "goal": s.goal, "sessionId": s.session_id, "sessionFile": format!("/agent/sessions/{}.jsonl", s.session_id),
        "messageCount": s.messages.len(),
    });
    let snapshot = json!({
        "activeSessionId": s.active_id, "summary": summary(s), "state": state,
        "messages": messages, "lastEventSequence": s.sequence,
        "lastEventCursor": cursor, "children": [],
    });
    Ok(json!({
        "activeSessionId": s.active_id,
        "client": {"id": conn.client_id, "capabilities": command.get("capabilities").cloned().unwrap_or(json!([]))},
        "replay": replay, "lastEventSequence": s.sequence, "lastEventCursor": cursor,
        "protocol": {"name": "prime-agent.daemon", "version": 7},
        "snapshot": snapshot, "state": state, "messages": messages,
    }))
}

/// Plays the events a test queued with `Fault::AroundNextAttach`: the stale one numbered with the current last
/// sequence, then the fresh one with the next. They reach the client after the attach response.
pub fn after_attach(shared: &Shared, active: &str) {
    let Some((fresh, stale)) = lock(&shared.control).after_attach.take() else {
        return;
    };
    let frame = {
        let st = lock(&shared.state);
        let Some(s) = st.sessions.get(active) else {
            return;
        };
        json!({
            "type": "session_event", "activeSessionId": active, "event": stale,
            "meta": {
                "activeSessionId": active, "id": format!("{active}:{}", s.sequence), "sequence": s.sequence,
                "cursor": {"generation": s.generation, "sequence": s.sequence}, "emittedAt": now_rfc3339(),
                "protocol": {"name": "prime-agent.daemon", "version": 7},
            },
        })
    };
    shared.broadcast(ConnEvent::Session(active.to_owned(), frame));
    shared.emit_session(active, fresh);
}

/// `detach`: stops pushes for a session; the session keeps running.
pub fn detach(conn: &mut ConnState, command: &Value) -> Reply {
    let active = command.get("activeSessionId").and_then(Value::as_str).unwrap_or_default();
    conn.attached.remove(active);
    Ok(Value::Null)
}

/// `kill`: stops the session's worker and archives it.
pub fn kill(shared: &Shared, command: &Value) -> Reply {
    let active = command.get("activeSessionId").and_then(Value::as_str).unwrap_or_default();
    if !lock(&shared.state).sessions.contains_key(active) {
        return Err(err("Unknown session"));
    }
    close_session(shared, active, "killed");
    Ok(Value::Null)
}

/// `roster_subscribe`: returns the roster and enables roster pushes.
pub fn roster_subscribe(shared: &Shared, conn: &mut ConnState) -> Reply {
    conn.roster = true;
    Ok(json!({ "roster": roster_rows(shared) }))
}

/// One roster row per session, as `AgentRosterEntry` (agentId is the session id).
pub fn roster_rows(shared: &Shared) -> Vec<Value> {
    lock(&shared.state)
        .sessions
        .values()
        .map(|s| {
            json!({
                "agentId": s.session_id, "status": roster_status(s),
                "summary": summary(s),
            })
        })
        .collect()
}

/// Pushes a roster change for one session to subscribed connections.
pub fn push_roster(shared: &Arc<Shared>, active: &str) {
    let row = {
        let st = lock(&shared.state);
        st.sessions
            .get(active)
            .map(|s| json!({"agentId": s.session_id, "status": roster_status(s), "summary": summary(s)}))
    };
    if let Some(row) = row {
        shared.broadcast(ConnEvent::Roster(json!({"type": "roster_update", "changed": [row]})));
    }
}

/// `list_saved_sessions`: one `session_list_item` per scripted saved session,
/// then the response. Returns every frame in write order.
pub fn list_saved(shared: &Shared, id: &Value, _command: &Value) -> Vec<Value> {
    let saved = &shared.scenario.saved_sessions;
    let mut frames: Vec<Value> =
        saved.iter().map(|item| json!({"type": "session_list_item", "session": item})).collect();
    frames.push(crate::handlers::ok_response(
        id,
        "list_saved_sessions",
        json!({"sessions": saved, "remaining": 0}),
    ));
    frames
}
