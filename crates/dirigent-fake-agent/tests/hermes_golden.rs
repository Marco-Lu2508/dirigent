//! Acceptance test H3-1: each `hermes-*` scenario's NDJSON output matches its golden file (session ids normalised).
//!
//! Set `DIRIGENT_UPDATE_GOLDEN=1` to rewrite the golden files after an intended scenario change; review the diff.

// Test-only: `expect` and `unwrap` are acceptable for setup that must not fail.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::path::PathBuf;

use serde_json::{Value, json};
use support::{FakeAgent, call, method, scenario_path};

/// One golden case: a scenario, the prompts sent in order, and whether the client advertises `elicitation.form`.
struct Case {
    scenario: &'static str,
    golden: &'static str,
    prompts: &'static [&'static str],
    form: bool,
}

const CASES: &[Case] = &[
    Case { scenario: "hermes-basic.json", golden: "hermes-basic", prompts: &["basic"], form: false },
    Case {
        scenario: "hermes-permission.json",
        golden: "hermes-permission",
        prompts: &["perm-check", "edit"],
        form: false,
    },
    Case {
        scenario: "hermes-elicitation.json",
        golden: "hermes-elicitation-form",
        prompts: &["ask"],
        form: true,
    },
    Case {
        scenario: "hermes-elicitation.json",
        golden: "hermes-elicitation-fallback",
        prompts: &["ask"],
        form: false,
    },
    Case { scenario: "hermes-config.json", golden: "hermes-config", prompts: &["config"], form: false },
    Case { scenario: "hermes-load.json", golden: "hermes-load", prompts: &["replay"], form: false },
    Case {
        scenario: "hermes-steer.json",
        golden: "hermes-steer",
        prompts: &["/steer now", "plain"],
        form: false,
    },
    Case { scenario: "hermes-lost-turn.json", golden: "hermes-lost-turn", prompts: &["lost"], form: false },
];

/// The answer a client gives to an agent request: `accept` for a form, else the first permission option.
fn answer_for(req: &Value) -> Value {
    if method(req) == Some("elicitation/create") {
        return json!({"action": "accept", "content": {"answer": "main"}});
    }
    let option = req["params"]["options"][0]["optionId"].clone();
    json!({"outcome": {"outcome": "selected", "optionId": option}})
}

/// Replaces session ids and agent-request ids (random UUIDs) with placeholders so golden files are stable.
fn normalise(value: &mut Value) {
    let is_request = value.get("method").is_some();
    match value {
        Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if key == "sessionId" && inner.is_string() {
                    *inner = json!("<session>");
                } else if key == "id" && is_request && inner.is_string() {
                    *inner = json!("<request-id>");
                } else {
                    normalise(inner);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(normalise),
        _ => {}
    }
}

/// Sends a prompt and returns the whole response object (`result` or `error`) plus every message seen before it.
fn prompt_raw(
    agent: &mut FakeAgent,
    params: Value,
    mut on_request: impl FnMut(&mut FakeAgent, &Value),
) -> (Value, Vec<Value>) {
    let id = agent.send_request("session/prompt", params);
    let mut seen = Vec::new();
    loop {
        let msg = agent.next_message();
        if support::is_response_to(&msg, id) {
            return (msg, seen);
        }
        if method(&msg).is_some() && msg.get("id").is_some() {
            on_request(agent, &msg);
        }
        seen.push(msg);
    }
}

/// Runs one case and returns its NDJSON output: every message seen, then the response line per prompt.
fn run_case(case: &Case) -> String {
    let mut agent = FakeAgent::spawn(Some(&scenario_path(case.scenario)));
    let caps = if case.form { json!({"elicitation": {"form": {}}}) } else { json!({}) };
    call(&mut agent, "initialize", json!({"protocolVersion": 1, "clientCapabilities": caps}));
    let (session, _) = call(&mut agent, "session/new", json!({"cwd": "/tmp", "mcpServers": []}));
    let sid = session["sessionId"].clone();

    let mut out = String::new();
    for text in case.prompts {
        let params = json!({"sessionId": sid, "prompt": [{"type": "text", "text": text}]});
        let (mut response, seen) =
            prompt_raw(&mut agent, params, |agent, req| agent.respond(&req["id"], answer_for(req)));
        for mut msg in seen {
            normalise(&mut msg);
            out.push_str(&msg.to_string());
            out.push('\n');
        }
        response.as_object_mut().map(|map| map.remove("id"));
        out.push_str(&response.to_string());
        out.push('\n');
    }
    out
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join(format!("{name}.ndjson"))
}

#[test]
fn h3_1_every_hermes_scenario_matches_its_golden_output() {
    let update = std::env::var_os("DIRIGENT_UPDATE_GOLDEN").is_some();
    for case in CASES {
        let actual = run_case(case);
        let path = golden_path(case.golden);
        if update {
            std::fs::create_dir_all(path.parent().expect("golden dir")).expect("create golden dir");
            std::fs::write(&path, &actual).expect("write golden");
            continue;
        }
        let expected = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing golden {}: {e}", path.display()));
        assert_eq!(actual, expected, "scenario {} differs from {}", case.scenario, path.display());
    }
}
