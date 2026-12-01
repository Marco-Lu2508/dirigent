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

/// File in the home that scripts the admin answers (skills, cron jobs, learning graph, model options) as one JSON
/// object. Without it, the GET routes answer the empty fixtures they always did.
pub const ADMIN_FILE: &str = "admin.json";
/// File in the home that records every write, one JSON line each: `method`, `path`, `query`, `ticket` and `body`.
pub const WRITE_LOG: &str = "admin-writes.log";

/// The scripted admin file of the home, when present and valid JSON.
fn scripted(home: &Path) -> Option<Value> {
    std::fs::read_to_string(home.join(ADMIN_FILE)).ok().and_then(|text| serde_json::from_str(&text).ok())
}

/// The value of `key` in a raw query string (`a=1&b=2`), without decoding.
fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
}

/// Fixture body for a native HTTP GET route, or `None` when the route is not modelled. `query` is the raw query string.
#[must_use]
pub fn http_body(path: &str, query: &str, home: &Path) -> Option<Value> {
    let script = scripted(home);
    let field =
        |key: &str, default: Value| script.as_ref().and_then(|s| s.get(key)).cloned().unwrap_or(default);
    if let Some(job) = path.strip_prefix("/api/cron/jobs/").and_then(|rest| rest.strip_suffix("/runs")) {
        return Some(
            json!({"runs": field("cron_runs", json!({})).get(job).cloned().unwrap_or(json!([])), "limit": 20}),
        );
    }
    match path {
        "/api/profiles" => Some(profiles_result(home)),
        // Real Hermes returns the skill rows as a bare list (hermes_cli/web_routers/skills.py, get_skills).
        "/api/skills" => Some(field("skills", json!([]))),
        "/api/skills/content" => {
            let name = query_value(query, "name")?;
            let content = field("skill_contents", json!({})).get(name)?.as_str()?.to_owned();
            Some(json!({"name": name, "content": content, "path": format!("skills/{name}/SKILL.md")}))
        }
        "/api/cron/jobs" => Some(json!({"jobs": field("cron_jobs", json!([]))})),
        "/api/learning/graph" => Some(field("learning_graph", json!({"nodes": [], "edges": []}))),
        "/api/learning/node" => {
            let id = query_value(query, "id")?;
            let node = field("memory_nodes", json!([])).as_array()?.iter().find(|n| n["id"] == id)?.clone();
            Some(
                json!({"ok": true, "kind": "memory", "id": id, "label": node["label"], "content": node["content"]}),
            )
        }
        "/api/model/options" => Some(field("model_options", json!({"providers": [], "models": []}))),
        _ => None,
    }
}

/// Records one write and answers it with the shape of the real route. `target` is the request target (path and
/// query), `ticket` the ticket it carried. Returns the status and the JSON body. Unknown routes answer 404.
#[must_use]
pub fn admin_write(home: &Path, method: &str, target: &str, ticket: &str, body: &[u8]) -> (u16, Value) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let parsed: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let line =
        json!({"method": method, "path": path, "query": query, "ticket": ticket, "body": parsed}).to_string();
    let logged = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join(WRITE_LOG))
        .and_then(|mut file| std::io::Write::write_all(&mut file, format!("{line}\n").as_bytes()));
    if logged.is_err() {
        return (500, json!({"detail": "cannot record the write"}));
    }
    route_write(home, method, path, &parsed).unwrap_or((404, json!({"detail": "Not Found"})))
}

/// The answer of a write route, or `None` when the route is not modelled.
fn route_write(home: &Path, method: &str, path: &str, body: &Value) -> Option<(u16, Value)> {
    // `/api/cron/jobs/{id}` is a job; `/api/cron/jobs/{id}/{action}` is an action on it.
    let cron = path.strip_prefix("/api/cron/jobs/").map(|rest| rest.split('/').collect::<Vec<_>>());
    let job_id = cron.as_ref().and_then(|parts| parts.first()).copied();
    let job_action = cron.as_ref().filter(|parts| parts.len() == 2).and_then(|parts| parts.get(1)).copied();
    let job_only = cron.as_ref().is_some_and(|parts| parts.len() == 1);
    let profile = path.strip_prefix("/api/profiles/").filter(|name| !name.contains('/'));
    let answer = match (method, path) {
        ("PUT", "/api/skills/toggle") => {
            json!({"ok": true, "name": body["name"], "enabled": body["enabled"]})
        }
        ("PUT", "/api/skills/content") | ("POST", "/api/skills") => {
            json!({"success": true, "name": body["name"]})
        }
        ("PUT" | "DELETE", "/api/learning/node") => {
            let id = body["id"].as_str().unwrap_or_default();
            if !memory_known(home, id) {
                let action = if method == "PUT" { "edit" } else { "delete" };
                return Some((400, json!({"detail": format!("{action} failed")})));
            }
            json!({"ok": true, "id": id})
        }
        ("POST", "/api/cron/jobs") => {
            let name = body["name"].as_str().unwrap_or_default();
            cron_job(
                "job-new",
                name,
                body["prompt"].as_str().unwrap_or_default(),
                body["schedule"].as_str()?,
                true,
            )
        }
        ("PUT", _) if job_only => {
            let mut job = cron_job_known(home, job_id?)?;
            let updates = &body["updates"];
            for key in ["name", "prompt", "schedule"] {
                if let Some(value) = updates.get(key).and_then(Value::as_str) {
                    job[key] = json!(value);
                }
            }
            job
        }
        ("POST", _) if job_action.is_some() => {
            let mut job = cron_job_known(home, job_id?)?;
            match job_action? {
                "resume" => job["enabled"] = json!(true),
                "trigger" => {}
                "pause" | "cancel" => job["enabled"] = json!(false),
                _ => return None,
            }
            job
        }
        ("DELETE", _) if job_only => {
            cron_job_known(home, job_id?)?;
            json!({"ok": true})
        }
        ("POST", "/api/profiles") => json!({"ok": true, "name": body["name"]}),
        ("PATCH", _) if profile.is_some() => json!({"ok": true, "name": body["new_name"]}),
        ("DELETE", _) if profile.is_some() => json!({"ok": true, "path": format!("profiles/{}", profile?)}),
        _ => return None,
    };
    Some((200, answer))
}

/// A job of the scripted `cron_jobs` with the given fields; `enabled` is the switch Hermes shows.
fn cron_job(id: &str, name: &str, prompt: &str, schedule: &str, enabled: bool) -> Value {
    json!({
        "id": id, "name": name, "prompt": prompt, "skills": [], "schedule": {}, "schedule_display": schedule,
        "enabled": enabled, "state": if enabled { "scheduled" } else { "paused" }, "deliver": "local",
    })
}

/// The scripted job with `id`, or `None` when the scripted file does not hold it (Hermes' `Job not found`).
fn cron_job_known(home: &Path, id: &str) -> Option<Value> {
    scripted(home)?.get("cron_jobs")?.as_array()?.iter().find(|job| job["id"] == id).cloned()
}

/// Whether the scripted learning graph holds the memory node `id`.
fn memory_known(home: &Path, id: &str) -> bool {
    scripted(home)
        .and_then(|s| {
            s.get("memory_nodes").and_then(Value::as_array).map(|nodes| nodes.iter().any(|n| n["id"] == id))
        })
        .unwrap_or(false)
}

/// Returns the accepted parameter keys for `method`, or `None` for an unknown method.
#[must_use]
pub fn accepted_keys(method: &str) -> Option<&'static [&'static str]> {
    METHODS.iter().find(|(name, _)| *name == method).map(|(_, keys)| *keys)
}
