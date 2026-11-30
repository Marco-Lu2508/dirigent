//! Prompt, steer and abort. Turns are played on a background task with Prime's
//! admission rules: a suspended session refuses plain prompts.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::handlers::{Reply, err};
use crate::lifecycle::push_roster;
use crate::state::{Shared, lock, str_field};

/// Prime's refusal for a plain prompt on a suspended session.
pub const SUSPENDED_MESSAGE: &str = "Cannot admit a session action while queued session input is suspended.";

/// `prompt`: starts a turn on a background task, or queues the message when busy.
pub fn prompt(shared: &Arc<Shared>, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let message = str_field(command, "message");
    let explicit = command.get("streamingBehavior").is_some();
    let token = {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(&active) else {
            return Err(err("Unknown session"));
        };
        if s.suspended && !explicit {
            return Err(err(SUSPENDED_MESSAGE));
        }
        if explicit {
            s.suspended = false;
        }
        if s.running {
            s.queued.push(message);
            return Ok(Value::Null);
        }
        s.running = true;
        s.turn_token += 1;
        s.turn_token
    };
    let shared = Arc::clone(shared);
    tokio::spawn(async move { run_turns(shared, active, token, message).await });
    Ok(Value::Null)
}

/// `steer`: queues into a running turn; answers `queued:false` when idle.
pub fn steer(shared: &Arc<Shared>, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let message = str_field(command, "message");
    let mut st = lock(&shared.state);
    let Some(s) = st.sessions.get_mut(&active) else {
        return Err(err("Unknown session"));
    };
    if !s.running {
        return Ok(json!({"queued": false}));
    }
    s.queued.push(message);
    Ok(json!({"queued": true}))
}

/// `abort`: stops the running turn, clears the queue and suspends queued input.
pub fn abort(shared: &Arc<Shared>, command: &Value) -> Reply {
    let active = str_field(command, "activeSessionId");
    let was_running = {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(&active) else {
            return Err(err("Unknown session"));
        };
        let was = s.running;
        s.running = false;
        s.turn_token += 1;
        s.queued.clear();
        s.suspended = true;
        was
    };
    if was_running {
        shared.emit_session(&active, json!({"type": "agent_end", "messages": [], "aborted": true}));
    }
    push_roster(shared, &active);
    Ok(Value::Null)
}

/// Plays turns while the token is current, then marks the session idle.
async fn run_turns(shared: Arc<Shared>, active: String, token: u64, first: String) {
    let mut message = first;
    loop {
        let index = take_turn_index(&shared, &active);
        if !play(&shared, &active, token, index, &message).await {
            return;
        }
        match next_queued(&shared, &active, token) {
            Some(next) => message = next,
            None => break,
        }
    }
    push_roster(&shared, &active);
}

/// Returns the next turn index and advances the session's script position.
fn take_turn_index(shared: &Shared, active: &str) -> usize {
    let mut st = lock(&shared.state);
    st.sessions.get_mut(active).map_or(0, |s| {
        let index = s.turn_index;
        s.turn_index += 1;
        index
    })
}

/// Pops the next queued message for the current turn, or marks the session idle.
fn next_queued(shared: &Shared, active: &str, token: u64) -> Option<String> {
    let mut st = lock(&shared.state);
    let s = st.sessions.get_mut(active)?;
    if s.turn_token != token {
        return None;
    }
    if s.queued.is_empty() {
        s.running = false;
        return None;
    }
    Some(s.queued.remove(0))
}

/// Plays one scripted turn. Returns `false` when the turn was superseded.
async fn play(shared: &Arc<Shared>, active: &str, token: u64, index: usize, message: &str) -> bool {
    push_roster(shared, active);
    for mut event in script(shared, index, message) {
        // A scripted `delayMs` holds the turn open, so tests can act while it runs.
        let delay = event.as_object_mut().and_then(|e| e.remove("delayMs")).and_then(|d| d.as_u64());
        if let Some(ms) = delay {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        if !is_current(shared, active, token) {
            return false;
        }
        record(shared, active, &event);
        shared.emit_session(active, event);
        tokio::task::yield_now().await;
    }
    if index == 0 {
        emit_family(shared, active);
    }
    true
}

/// Keeps the session state in step with a played event: finished messages join the transcript, and goal
/// updates become the session's goal.
fn record(shared: &Shared, active: &str, event: &Value) {
    let mut st = lock(&shared.state);
    let Some(s) = st.sessions.get_mut(active) else {
        return;
    };
    if event["type"] == "message_end" {
        s.messages.push(event["message"].clone());
    } else if event["type"] == "goal_update" {
        s.goal = event.get("goal").cloned();
    }
}

/// Starts the turn Prime runs by itself after a compaction while a goal is active: no user message, one
/// assistant reply. Does nothing when no goal is active or a turn already runs.
pub fn goal_continuation(shared: &Arc<Shared>, active: &str) {
    let token = {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(active) else {
            return;
        };
        let active_goal =
            s.goal.as_ref().and_then(|g| g.get("status")).and_then(Value::as_str) == Some("active");
        if !active_goal || s.running {
            return;
        }
        s.running = true;
        s.turn_token += 1;
        s.turn_token
    };
    let shared = Arc::clone(shared);
    let active = active.to_owned();
    tokio::spawn(async move {
        let reply = json!({"role": "assistant", "content": "continuing the goal", "timestamp": now_ms()});
        let events = [
            json!({"type": "agent_start"}),
            json!({"type": "message_start", "message": {"role": "assistant", "content": ""}}),
            json!({"type": "message_end", "message": reply}),
            json!({"type": "agent_end", "messages": []}),
        ];
        for event in events {
            if !is_current(&shared, &active, token) {
                return;
            }
            record(&shared, &active, &event);
            shared.emit_session(&active, event);
            tokio::task::yield_now().await;
        }
        if let Some(s) = lock(&shared.state).sessions.get_mut(&active)
            && s.turn_token == token
        {
            s.running = false;
        }
        push_roster(&shared, &active);
    });
}

/// Milliseconds since the Unix epoch, the unit of Prime message timestamps.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Emits the scripted sub-agent family once per session, on the first turn.
fn emit_family(shared: &Shared, active: &str) {
    let first = {
        let mut st = lock(&shared.state);
        let Some(s) = st.sessions.get_mut(active) else {
            return;
        };
        let first = !s.family_emitted;
        s.family_emitted = true;
        first
    };
    if !first {
        return;
    }
    for child in &shared.scenario.family {
        shared.emit_session(active, json!({"type": "rlm_child_update", "child": child}));
    }
}

/// Whether a turn is still the session's current turn.
fn is_current(shared: &Shared, active: &str, token: u64) -> bool {
    lock(&shared.state).sessions.get(active).is_some_and(|s| s.running && s.turn_token == token)
}

/// The events of turn `index`, with `{text}` replaced by the prompt message.
fn script(shared: &Shared, index: usize, message: &str) -> Vec<Value> {
    let turns = &shared.scenario.turns;
    let raw = match turns.get(index.min(turns.len().saturating_sub(1))) {
        Some(events) if !events.is_empty() => events.clone(),
        _ => default_turn(),
    };
    raw.iter().map(|event| fill(event, message)).collect()
}

/// Replaces `{text}` in every string of a JSON value.
fn fill(value: &Value, message: &str) -> Value {
    match value {
        Value::String(s) => Value::String(s.replace("{text}", message)),
        Value::Array(items) => Value::Array(items.iter().map(|v| fill(v, message)).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), fill(v, message))).collect()),
        other => other.clone(),
    }
}

/// The built-in turn: echoes the prompt back, with the scripted engine's string content.
fn default_turn() -> Vec<Value> {
    vec![
        json!({"type": "agent_start"}),
        json!({"type": "turn_start"}),
        json!({"type": "message_start", "message": {"role": "user", "content": "{text}"}}),
        json!({"type": "message_end", "message": {"role": "user", "content": "{text}"}}),
        json!({"type": "message_update", "message": {"role": "assistant", "content": ""}}),
        json!({"type": "message_end", "message": {"role": "assistant", "content": "echo: {text}"}}),
        json!({"type": "turn_end", "message": {"role": "assistant", "content": "echo: {text}"}}),
        json!({"type": "agent_end", "messages": []}),
    ]
}
