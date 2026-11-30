//! In-memory gateway model seeded from `HERMES_HOME`: profiles, runtime description and the HTTP fixtures.

use std::path::Path;

use serde_json::{Value, json};

/// Methods the fake gateway answers, with the parameter keys each one accepts.
/// Unknown keys are refused with code 4001, as the real gateway does ("client and backend out of sync").
pub const METHODS: &[(&str, &[&str])] = &[
    ("gateway.ping", &[]),
    ("runtime.describe", &[]),
    ("profiles.list", &[]),
    ("session.list", &["scope", "cursor"]),
    ("model.options", &["profile"]),
    ("subagent.list", &["session_id"]),
    ("subagent.steer", &["session_id", "subagent_id", "text"]),
    ("subagent.interrupt", &["session_id", "subagent_id"]),
];

/// File in the home that scripts the `subagent.list` answer: a JSON object `{"subagents": [..]}`.
pub const SUBAGENTS_FILE: &str = "subagents.json";
/// File in the home that records every `subagent.steer` and `subagent.interrupt` call, one JSON line each.
pub const SUBAGENT_LOG: &str = "subagent-actions.log";

/// The `subagent.list` result: the scripted file of the home, or an empty list.
#[must_use]
pub fn subagent_list(home: &Path) -> Value {
    std::fs::read_to_string(home.join(SUBAGENTS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({"subagents": []}))
}

/// Records a `subagent.steer` or `subagent.interrupt` call and returns the result Hermes gives for it.
#[must_use]
pub fn subagent_action(home: &Path, method: &str, params: &Value) -> Value {
    let line = json!({"method": method, "params": params}).to_string();
    let logged = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join(SUBAGENT_LOG))
        .and_then(|mut file| std::io::Write::write_all(&mut file, format!("{line}\n").as_bytes()));
    if logged.is_err() {
        return json!({"error": "cannot record the call"});
    }
    if method == "subagent.steer" { json!({"status": "queued"}) } else { json!({"found": true}) }
}

/// Lists `default` plus every directory under `<home>/profiles/`, sorted by name.
#[must_use]
pub fn profile_names(home: &Path) -> Vec<String> {
    let mut names = vec![String::from("default")];
    if let Ok(entries) = std::fs::read_dir(home.join("profiles")) {
        let mut extra: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        extra.sort();
        names.extend(extra);
    }
    names
}

/// The `profiles.list` result for `home`.
#[must_use]
pub fn profiles_result(home: &Path) -> Value {
    let rows: Vec<Value> = profile_names(home)
        .into_iter()
        .map(|name| json!({"name": name, "is_default": name == "default"}))
        .collect();
    json!({"profiles": rows})
}

/// The `runtime.describe` result: the capabilities Dirigent checks before it creates a session (ref §3.1).
#[must_use]
pub fn runtime_description() -> Value {
    json!({
        "capabilities": [
            "durable-admission-v1",
            "event-replay-v1",
            "acp-editor-policy-v1",
            "session-client-v1",
            "session-transcript-v1"
        ],
        "session_create": {"sources": ["acp"]},
        "protocol": 1
    })
}

/// Fixture body for a native HTTP route, or `None` when the route is not modelled.
#[must_use]
pub fn http_body(path: &str, home: &Path) -> Option<Value> {
    match path {
        "/api/profiles" => Some(profiles_result(home)),
        // Real Hermes returns the skill rows as a bare list (hermes_cli/web_routers/skills.py, get_skills).
        "/api/skills" => Some(json!([])),
        "/api/cron/jobs" => Some(json!({"jobs": []})),
        "/api/learning/graph" => Some(json!({"nodes": [], "edges": []})),
        "/api/model/options" => Some(json!({"providers": [], "models": []})),
        _ => None,
    }
}

/// Returns the accepted parameter keys for `method`, or `None` for an unknown method.
#[must_use]
pub fn accepted_keys(method: &str) -> Option<&'static [&'static str]> {
    METHODS.iter().find(|(name, _)| *name == method).map(|(_, keys)| *keys)
}
