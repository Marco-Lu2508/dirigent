//! Scenarios S1–S3 for the fixture recorder. Each one starts its own real daemon and records every frame.
//! Scripts are the model-free seams from P1-prime-protocol.md section 8. Nothing here calls a model.

use std::fs;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::anonymise::Anonymiser;
use super::raw_client::{Direction, RawClient};
use super::real_prime::RealPrime;

/// Fixture directory, relative to the crate.
pub const FIXTURE_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

/// Waits for the current turn to end. Returns the frames read.
pub async fn until_agent_end(client: &mut RawClient) -> Vec<Value> {
    client
        .until(
            |f| f["type"] == json!("session_event") && f["event"]["type"] == json!("agent_end"),
            Duration::from_secs(15),
        )
        .await
}

/// Creates a scripted session named `name` and returns its active id.
pub async fn create_session(prime: &RealPrime, client: &mut RawClient, name: &str, script: Value) -> String {
    create_session_with_config(prime, client, name, script, json!({})).await
}

/// Creates a scripted session named `name` with extra create-config keys merged into `config` (for example
/// `childScript`, a path written with [`RealPrime::script`]). Returns the active id.
pub async fn create_session_with_config(
    prime: &RealPrime,
    client: &mut RawClient,
    name: &str,
    script: Value,
    extra_config: Value,
) -> String {
    let script_path = prime.script(name, &script);
    let mut config = json!({
        "cwd": prime.work,
        "sessionDir": prime.agent_dir.join("sessions"),
        "script": script_path,
    });
    if let (Some(base), Some(extra)) = (config.as_object_mut(), extra_config.as_object()) {
        base.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    let resp = client
        .request(json!({
            "type": "create",
            "name": name,
            "telemetryDisabled": true,
            "lifecycle": "resident",
            "config": config,
        }))
        .await;
    resp["data"]["id"].as_str().expect("create returns an active id").to_owned()
}

/// Attaches to `id` with the default capabilities and returns the response.
pub async fn attach(client: &mut RawClient, id: &str) -> Value {
    client
        .request(json!({
            "type": "attach",
            "activeSessionId": id,
            "capabilities": ["attach_snapshot", "event_sequence"],
        }))
        .await
}

/// Sends a plain prompt that follows the running turn, then waits for the turn to end.
pub async fn prompt(client: &mut RawClient, id: &str, message: &str) -> Vec<Value> {
    client
        .request(json!({
            "type": "prompt",
            "activeSessionId": id,
            "message": message,
            "streamingBehavior": "followUp",
        }))
        .await;
    until_agent_end(client).await
}

/// Writes one fixture file: one JSON line per frame, anonymised, with `daemon_hello` first.
pub fn save(name: &str, frames: &[(Direction, Value)], anon: &Anonymiser) {
    let mut out = String::new();
    for (dir, frame) in frames {
        let mut frame = frame.clone();
        scrub(&mut frame);
        anon.apply(&mut frame);
        let dir = match dir {
            Direction::In => "in",
            Direction::Out => "out",
        };
        out.push_str(&json!({ "dir": dir, "frame": frame }).to_string());
        out.push('\n');
    }
    let path = Path::new(FIXTURE_DIR).join(format!("{name}.jsonl"));
    fs::create_dir_all(FIXTURE_DIR).expect("create fixture dir");
    fs::write(path, out).expect("write fixture");
}

/// Removes the per-daemon owner token, which is a session secret rather than protocol data.
fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.contains_key("supervisorOwnerToken") {
                map.insert("supervisorOwnerToken".to_owned(), json!("<redacted>"));
            }
            map.values_mut().for_each(scrub);
        }
        Value::Array(items) => items.iter_mut().for_each(scrub),
        _ => {}
    }
}

/// Anonymiser for one harness run: temp paths, binary dir, home, user name and uid.
pub fn anonymiser(prime: &RealPrime) -> Anonymiser {
    Anonymiser {
        tmp_root: prime.tmp_root().display().to_string(),
        binary_dir: prime.binary.parent().map(|p| p.display().to_string()),
        home: std::env::var("HOME").ok(),
        user: std::env::var("USER").ok(),
        uid: current_uid(),
    }
}

/// Real uid of this process, read from `/proc/self/status`.
pub fn current_uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("Uid:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn script_turns() -> Value {
    json!({ "responses": [
        { "text": "first answer", "toolCalls": [
            { "toolCallId": "call-1", "toolName": "bash", "args": { "command": "ls" }, "result": "a.txt", "delayMs": 200 }
        ] },
        "second answer"
    ] })
}

/// S1: daemon basics, a scripted turn with a tool call, and every `get_*` read.
pub async fn s1_basics(prime: &RealPrime, client: &mut RawClient) -> String {
    client.request(json!({ "type": "list" })).await;
    client.request(json!({ "type": "roster_subscribe" })).await;
    let id = create_session(prime, client, "s1-basics", script_turns()).await;
    attach(client, &id).await;
    prompt(client, &id, "hello").await;
    for cmd in [
        "get_state",
        "get_messages",
        "get_session_stats",
        "get_session_header",
        "get_queue",
        "get_rlm_children",
        "get_context_tree",
        "get_rlm_max_depth_status",
        "get_available_models",
    ] {
        client.request(json!({ "type": cmd, "activeSessionId": id })).await;
    }
    client.request(json!({ "type": "detach", "activeSessionId": id })).await;
    id
}

/// S2: heartbeats set, get, list and pause, with the `heartbeats_changed` broadcasts.
pub async fn s2_heartbeats(prime: &RealPrime, client: &mut RawClient) {
    let id = create_session(prime, client, "s2-heartbeats", script_turns()).await;
    attach(client, &id).await;
    client
        .request(json!({ "type": "heartbeat_set", "activeSessionId": id, "schedule": "every 1h", "prompt": "status check" }))
        .await;
    client.request(json!({ "type": "heartbeat_get", "activeSessionId": id })).await;
    client.request(json!({ "type": "heartbeats_list" })).await;
    client.request(json!({ "type": "heartbeat_update", "activeSessionId": id, "action": "pause" })).await;
    client.until(|f| f["type"] == json!("heartbeats_changed"), Duration::from_secs(2)).await;
}

/// S3: compaction with an active goal, then the goal-continuation turn.
pub async fn s3_compaction(prime: &RealPrime, client: &mut RawClient) {
    let script = json!({
        "responses": ["first answer", "second answer"],
        "compaction": { "responses": [{ "summary": "compacted summary" }] },
        "goal": { "status": "active", "objective": "ship the probe", "emitUpdateOnPrompt": true },
    });
    let id = create_session(prime, client, "s3-compaction", script).await;
    attach(client, &id).await;
    prompt(client, &id, "hello").await;
    client.request(json!({ "type": "compact", "activeSessionId": id, "customInstructions": "focus" })).await;
    until_agent_end(client).await;
}
