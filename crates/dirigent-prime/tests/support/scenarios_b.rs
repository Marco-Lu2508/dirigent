//! Scenarios S4–S7 for the fixture recorder: faux streaming and slash commands, exports and resume, crash
//! recovery, and kill. Nothing here calls a model; the faux engine is scripted.

use std::time::Duration;

use serde_json::{Value, json};

use super::raw_client::{Direction, RawClient};
use super::real_prime::RealPrime;
use super::scenarios::{anonymiser, attach, create_session, prompt, save};

/// S4: faux streaming deltas, `/goal --budget` reaching `budget_limited`, `/autonomous`, `/compact`,
/// `set_thinking_level`, and `set_model` refused with `model_provider_unauthenticated`.
pub async fn s4_faux(prime: &RealPrime, client: &mut RawClient) {
    let faux = json!({
        "engine": "faux",
        "reasoning": true,
        "tokensPerSecond": 2000,
        "repeatLastResponse": true,
        "responses": ["ok, working on it"],
    });
    let id = create_session(prime, client, "s4-faux", faux).await;
    attach(client, &id).await;
    prompt(client, &id, "hello").await;
    prompt(client, &id, "/goal --budget 5000 finish the probe").await;
    client
        .until(
            |f| {
                f["event"]["type"] == json!("goal_update")
                    && f["event"]["goal"]["status"] == json!("budget_limited")
            },
            Duration::from_secs(15),
        )
        .await;
    client.request(json!({ "type": "set_thinking_level", "activeSessionId": id, "level": "high" })).await;
    client
        .request(
            json!({ "type": "set_model", "activeSessionId": id, "provider": "openai", "modelId": "gpt-5" }),
        )
        .await;
    client.request(json!({ "type": "prompt", "activeSessionId": id, "message": "/autonomous on", "streamingBehavior": "followUp" })).await;
    client.request(json!({ "type": "prompt", "activeSessionId": id, "message": "/autonomous status", "streamingBehavior": "followUp" })).await;
    client.request(json!({ "type": "compact", "activeSessionId": id })).await;
    client.until(|f| f["type"] == json!("session_event"), Duration::from_secs(5)).await;
}

/// S5: exports, re-attach with the current cursor (`complete`), with a stale one (`unavailable`), and a
/// chunked snapshot.
pub async fn s5_export_resume(prime: &RealPrime, client: &mut RawClient) {
    let script = json!({ "responses": ["first answer", "second answer"] });
    let id = create_session(prime, client, "s5-export", script).await;
    attach(client, &id).await;
    prompt(client, &id, "hello").await;
    let jsonl = prime.work.join("export.jsonl");
    let html = prime.work.join("export.html");
    client.request(json!({ "type": "export_jsonl", "activeSessionId": id, "outputPath": jsonl })).await;
    client.request(json!({ "type": "export_html", "activeSessionId": id, "outputPath": html })).await;

    let current = client
        .request(json!({ "type": "attach", "activeSessionId": id, "capabilities": ["attach_snapshot", "event_sequence"] }))
        .await;
    let cursor = current["data"]["lastEventCursor"].clone();
    client.request(json!({ "type": "attach", "activeSessionId": id, "resumeCursor": cursor })).await;
    client
        .request(json!({
            "type": "attach",
            "activeSessionId": id,
            "resumeCursor": { "generation": "stale-generation", "sequence": 0 },
        }))
        .await;
    client
        .request(json!({
            "type": "attach",
            "activeSessionId": id,
            "capabilities": ["attach_snapshot", "event_sequence", "chunked_snapshot"],
        }))
        .await;
    client.until(|f| f["type"] == json!("session_snapshot_end"), Duration::from_secs(5)).await;
}

/// S6: supervisor SIGKILL, a new supervisor on the same socket, the session listed again, and re-attach.
pub async fn s6_crash(prime: &mut RealPrime, client: &mut RawClient) -> Vec<(Direction, Value)> {
    let id = create_session(prime, client, "s6-crash", json!({ "responses": ["first answer"] })).await;
    attach(client, &id).await;
    prompt(client, &id, "hello").await;
    let mut log = client.take_log();

    prime.kill_supervisor();
    prime.restart().await;
    let mut after = RawClient::connect(&prime.socket).await.expect("reconnect after restart");
    after.request(json!({ "type": "list" })).await;
    attach(&mut after, &id).await;
    log.extend(after.take_log());
    log
}

/// S7: `kill`, then `list {all}` showing the session as `archived`.
pub async fn s7_kill(prime: &RealPrime, client: &mut RawClient) {
    let id = create_session(prime, client, "s7-kill", json!({ "responses": ["first answer"] })).await;
    attach(client, &id).await;
    client.request(json!({ "type": "kill", "activeSessionId": id })).await;
    client.until(|f| f["type"] == json!("session_closed"), Duration::from_secs(5)).await;
    client.request(json!({ "type": "list", "all": true })).await;
}

/// Writes the fixture file for a scenario from its recorded log.
pub fn finish(name: &str, prime: &RealPrime, log: &[(Direction, Value)]) {
    save(name, log, &anonymiser(prime));
}
