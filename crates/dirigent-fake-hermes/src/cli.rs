//! The `gateway attach` / `tickets` CLI shim: prints verdicts and serves ticket requests over stdio.

use serde_json::json;

/// The verdict line for `gateway attach --json` when no gateway is running.
#[must_use]
pub fn absent_verdict() -> String {
    json!({"state": "absent"}).to_string()
}

/// The verdict line for `gateway attach --json` when the gateway is ready.
#[must_use]
pub fn ready_verdict(port: u16, ticket: &str) -> String {
    json!({
        "state": "ready",
        "url": format!("ws://127.0.0.1:{port}/api/ws"),
        "protocol": "hermes-gateway-v1",
        "protocols": ["hermes-gateway-v1"],
        "ticket": ticket,
    })
    .to_string()
}

/// The `hello` line that `gateway tickets --serve` prints first.
#[must_use]
pub fn tickets_hello(port: u16) -> String {
    json!({"protocol": 1, "endpoint": {"url": format!("ws://127.0.0.1:{port}/api/ws")}}).to_string()
}

/// Answers one `gateway tickets --serve` request line `{"id","purpose","profile"?}`.
///
/// Returns the reply line. Garbage input yields an error reply, never a panic.
#[must_use]
pub fn ticket_reply(line: &str, mint: impl Fn(&str) -> Option<String>) -> String {
    let parsed: Result<serde_json::Value, _> = serde_json::from_str(line);
    let Ok(request) = parsed else {
        return json!({"id": null, "ok": false, "error": "invalid json"}).to_string();
    };
    let id = request.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let purpose = request.get("purpose").and_then(|p| p.as_str()).unwrap_or_default();
    match mint(purpose) {
        Some(ticket) => json!({"id": id, "ok": true, "ticket": ticket, "expires_in": 30}).to_string(),
        None => json!({"id": id, "ok": false, "error": "unknown purpose"}).to_string(),
    }
}
