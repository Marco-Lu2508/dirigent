//! Records normalised contract steps to fixture files, and compares live steps against them.
//!
//! A fixture file is `<name>.json`: a JSON array of normalised steps. With `DIRIGENT_RECORD=1` the recorder
//! overwrites the file; otherwise the comparer reads it and reports every difference.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::normalise::{diff, normalise};

/// The environment variable that switches the contract tests from comparing to recording.
pub const RECORD_VAR: &str = "DIRIGENT_RECORD";

/// Whether this run records fixtures (`DIRIGENT_RECORD=1`) instead of comparing them.
#[must_use]
pub fn recording() -> bool {
    std::env::var(RECORD_VAR).is_ok_and(|v| v == "1")
}

/// The fixture file of a contract test, under the crate's `tests/fixtures/hermes-contract` directory.
#[must_use]
pub fn fixture_path(name: &str) -> PathBuf {
    fixture_dir().join(format!("{name}.json"))
}

/// The committed fixture directory.
#[must_use]
pub fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hermes-contract")
}

/// Every fixture a complete recording holds: one per contract test 1 to 7.
pub const FIXTURE_NAMES: [&str; 7] = [
    "contract_1_text_reply",
    "contract_2_terminal_approval",
    "contract_3_edit_approval",
    "contract_4_clarify_question",
    "contract_5_switch_model",
    "contract_6_close_and_resume",
    "contract_7_admin_round_trips",
];

/// Records into the committed directory when `DIRIGENT_RECORD=1`, else compares with the committed fixture.
pub fn record_or_compare(name: &str, steps: &[Value]) {
    if recording() {
        record_in(&fixture_dir(), name, steps);
    } else {
        compare_in(&fixture_dir(), name, steps);
    }
}

/// Records `steps` as the fixture `name`, normalised, one JSON array.
///
/// # Panics
///
/// Panics when the fixture cannot be written; a contract test must not pass without its fixture.
pub fn record_in(dir: &Path, name: &str, steps: &[Value]) {
    let normal: Vec<Value> = canonical_order(steps).iter().map(normalise).collect();
    let path = dir.join(format!("{name}.json"));
    std::fs::create_dir_all(path.parent().expect("fixture dir")).expect("create the fixture directory");
    let text = serde_json::to_string_pretty(&normal).expect("serialise the fixture");
    std::fs::write(&path, format!("{text}\n")).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

/// Compares `steps` with the committed fixture `name`. Panics with a readable diff on any difference, and when the
/// fixture is missing (which means it was never recorded).
///
/// # Panics
///
/// Panics on a missing fixture, an unreadable fixture, or any difference between the normalised recording and the
/// normalised live steps.
pub fn compare_in(dir: &Path, name: &str, steps: &[Value]) {
    let path = dir.join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("fixture {} is missing; record it with DIRIGENT_RECORD=1 and commit it", path.display())
    });
    let recorded: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    let live: Vec<Value> = canonical_order(steps).iter().map(normalise).collect();
    let recorded = match recorded {
        Value::Array(items) => Value::Array(collapse_polls(&items)),
        other => other,
    };
    if let Some(report) = diff(&recorded, &Value::Array(live)) {
        panic!("{}: {report}", path.display());
    }
}

/// `session/update` kinds that Hermes sends from background tasks next to a turn: which of them arrives first is a
/// race, not part of the contract. Runs of them are put in a fixed order before recording and comparing.
const UNORDERED_UPDATES: [&str; 4] =
    ["usage_update", "session_info_update", "config_option_update", "available_commands_update"];

fn unordered_kind(step: &Value) -> Option<&str> {
    let kind = step.pointer("/frame/params/update/sessionUpdate")?.as_str()?;
    (step["direction"] == "incoming" && UNORDERED_UPDATES.contains(&kind)).then_some(kind)
}

/// Gateway methods the driver calls on a timer while a turn runs (`subagents.rs` polls `subagent.list` every second):
/// how many polls fit into a run depends on timing, so the count is not part of the contract.
const POLLING_METHODS: [&str; 1] = ["subagent.list"];

fn polling_exchange(step: &Value) -> bool {
    step["channel"] == "rpc" && step["method"].as_str().is_some_and(|m| POLLING_METHODS.contains(&m))
}

/// True for a polling answer that reports nothing: every value of the response is empty (`{"delegations": [],
/// "subagents": []}`). Whether such a poll fits into a run at all depends on how long the run takes (a run under one
/// second has none), so an empty poll is not part of the contract, not even once.
fn idle_poll(step: &Value) -> bool {
    polling_exchange(step)
        && step["response"].as_object().is_some_and(|fields| {
            fields.values().all(|v| {
                v.is_null()
                    || v.as_array().is_some_and(Vec::is_empty)
                    || v.as_object().is_some_and(serde_json::Map::is_empty)
            })
        })
}

/// The steps without idle polls, and of several identical polls that report something (same channel, method, request
/// and response, adjacent or not) only the first stays. A poll with another response is a different step and stays.
#[must_use]
pub fn collapse_polls(steps: &[Value]) -> Vec<Value> {
    let mut seen: Vec<Value> = Vec::new();
    let mut out = Vec::with_capacity(steps.len());
    for step in steps {
        if idle_poll(step) {
            continue;
        }
        if polling_exchange(step) {
            let key = normalise(step);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
        }
        out.push(step.clone());
    }
    out
}

/// The steps with repeated polls collapsed and every run of consecutive racing meta updates sorted by kind (stable,
/// so equal kinds keep their order). A configOptions update carries the same options whenever it is sent, so the
/// sort loses nothing.
#[must_use]
pub fn canonical_order(steps: &[Value]) -> Vec<Value> {
    let mut out = collapse_polls(steps);
    let mut start = 0;
    while start < out.len() {
        if unordered_kind(&out[start]).is_none() {
            start += 1;
            continue;
        }
        let end = (start..out.len()).find(|&i| unordered_kind(&out[i]).is_none()).unwrap_or(out.len());
        out[start..end].sort_by_key(|step| unordered_kind(step).map(str::to_owned));
        start = end;
    }
    out
}
