#![allow(clippy::unnecessary_wraps, reason = "handlers share the Reply signature the dispatcher expects")]
//! Heartbeats: per-session and daemon-wide scheduled prompts. Every change
//! broadcasts `heartbeats_changed` to all connections.

use serde_json::{Value, json};

use crate::handlers::{Reply, err};
use crate::state::{ConnEvent, Shared, State, lock, now_rfc3339, str_field};

/// Broadcasts `heartbeats_changed` to every connection.
fn changed(shared: &Shared) {
    shared.broadcast(ConnEvent::All(json!({"type": "heartbeats_changed"})));
}

/// The heartbeat job id of a session, if it has one.
fn job_for(st: &State, active: &str) -> Option<String> {
    st.heartbeats
        .iter()
        .find(|(_, job)| job.get("activeSessionId").and_then(Value::as_str) == Some(active))
        .map(|(id, _)| id.clone())
}

/// `heartbeat_set`: replaces the session's heartbeat with a new job.
pub fn set(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let job = {
        let mut st = lock(&shared.state);
        if !st.sessions.contains_key(&active) {
            return Err(err("Unknown session"));
        }
        if let Some(old) = job_for(&st, &active) {
            st.heartbeats.remove(&old);
        }
        let id = format!("hb-{:04}", st.next_counter());
        let delivery = command.get("deliveryMode").and_then(Value::as_str).unwrap_or("steer");
        let job = json!({
            "id": id, "activeSessionId": active, "status": "active",
            "prompt": str_field(command, "prompt"), "deliveryMode": delivery,
            "schedule": {"kind": "interval", "expression": str_field(command, "schedule")},
            "createdAt": now_rfc3339(), "runCount": 0, "runtimeKind": "top-level",
        });
        st.heartbeats.insert(id, job.clone());
        job
    };
    changed(shared);
    Ok(json!({"heartbeat": job}))
}

/// `heartbeat_get`: the session's heartbeat, or null.
pub fn get(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let st = lock(&shared.state);
    let job = job_for(&st, &active).and_then(|id| st.heartbeats.get(&id).cloned());
    Ok(json!({"heartbeat": job}))
}

/// `heartbeat_update`: `pause` and `resume` change the status; any other action clears the job.
pub fn update(shared: &Shared, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let action = str_field(command, "action");
    let result = {
        let mut st = lock(&shared.state);
        let Some(id) = job_for(&st, &active) else {
            return Ok(json!({"heartbeat": null}));
        };
        match action.as_str() {
            "pause" | "resume" => {
                let status = if action == "pause" { "paused" } else { "active" };
                st.heartbeats.get_mut(&id).map(|job| {
                    job["status"] = json!(status);
                    job.clone()
                })
            }
            _ => {
                st.heartbeats.remove(&id);
                None
            }
        }
    };
    changed(shared);
    Ok(json!({"heartbeat": result}))
}

/// `heartbeats_list`: every heartbeat job, daemon-wide.
pub fn list(shared: &Shared) -> Reply {
    let st = lock(&shared.state);
    let heartbeats: Vec<Value> = st.heartbeats.values().map(|job| json!({"job": job})).collect();
    Ok(json!({"heartbeats": heartbeats}))
}

/// `heartbeat_manage`: pause, resume or stop one job by id.
pub fn manage(shared: &Shared, command: &Value) -> Reply {
    let job_id = str_field(command, "jobId");
    let action = str_field(command, "action");
    let job = {
        let mut st = lock(&shared.state);
        let Some(job) = st.heartbeats.get_mut(&job_id) else {
            return Err(err("Unknown heartbeat"));
        };
        let status = match action.as_str() {
            "pause" => "paused",
            "stop" => "cancelled",
            _ => "active",
        };
        job["status"] = json!(status);
        job.clone()
    };
    changed(shared);
    Ok(json!({"heartbeat": job}))
}
