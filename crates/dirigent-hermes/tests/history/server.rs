//! A scripted gateway on 127.0.0.1 that answers `session.list` and `session.transcript` from the generated fixtures
//! (`tests/fixtures/history`), a few rows per page, so paging, cursors and the `reset` flag are exercised. It speaks
//! only as much of the protocol as the client needs and never touches a real Hermes.

use std::path::Path;
use std::sync::{Arc, Mutex};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};

/// How the server behaves.
#[derive(Clone, Default)]
pub struct Script {
    /// Sessions per `session.list` page.
    pub list_page: usize,
    /// Rows per `session.transcript` page.
    pub rows_page: usize,
    /// The second transcript page answers `reset: true` and starts again from the first row.
    pub reset_once: bool,
    /// Answer every `session.transcript` with this result instead.
    pub transcript_override: Option<Value>,
}

/// The server and what it has seen.
pub struct Server {
    pub url: String,
    /// The `params` of every request, by method.
    pub seen: Arc<Mutex<Vec<(String, Value)>>>,
}

fn load(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).expect("fixture file")).expect("fixture json")
}

/// The gateway's `session.list` row of a fixture listing entry.
fn list_row(entry: &Value) -> Value {
    let mut row = json!({"running": false});
    for key in [
        "session_id",
        "id",
        "title",
        "source",
        "started_at",
        "last_active_at",
        "message_count",
        "model",
        "cwd",
    ] {
        row[key] = entry[key].clone();
    }
    row
}

pub async fn start(dir: &Path, script: Script) -> Server {
    let listing = load(dir, "sessions.json");
    let mut transcripts = serde_json::Map::new();
    for entry in listing.as_array().expect("listing") {
        let id = entry["session_id"].as_str().expect("id");
        transcripts.insert(id.to_owned(), load(dir, &format!("expected/{id}.json")));
    }
    let listing = Arc::new(listing);
    let transcripts = Arc::new(transcripts);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let url = format!("ws://127.0.0.1:{}/api/ws", listener.local_addr().expect("addr").port());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (listing, transcripts, script, log) =
                (listing.clone(), transcripts.clone(), script.clone(), log.clone());
            tokio::spawn(async move {
                let check = |_: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
                    response
                        .headers_mut()
                        .insert("sec-websocket-protocol", "hermes-gateway-v1".parse().expect("header"));
                    Ok(response)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, check).await else { return };
                let ready = json!({"jsonrpc": "2.0", "method": "event", "params": {"type": "gateway.ready", "payload": {}}});
                let _ = ws.send(Message::Text(ready.to_string().into())).await;
                let mut reset_sent = false;
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
                    let (method, params) =
                        (frame["method"].as_str().unwrap_or_default().to_owned(), frame["params"].clone());
                    log.lock().expect("log").push((method.clone(), params.clone()));
                    let result = match method.as_str() {
                        "gateway.ping" => json!({"ok": true}),
                        "session.list" => list_page(&listing, &params, script.list_page),
                        "session.transcript" => match &script.transcript_override {
                            Some(value) => value.clone(),
                            None => transcript_page(&transcripts, &params, &script, &mut reset_sent),
                        },
                        _ => json!({}),
                    };
                    let reply = json!({"jsonrpc": "2.0", "id": frame["id"], "result": result});
                    if ws.send(Message::Text(reply.to_string().into())).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Server { url, seen }
}

fn list_page(listing: &Value, params: &Value, size: usize) -> Value {
    let all = listing.as_array().expect("listing");
    let start = params["cursor"].as_str().and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
    let end = (start + size.max(1)).min(all.len());
    let next = (end < all.len()).then(|| end.to_string());
    json!({"sessions": all[start..end].iter().map(list_row).collect::<Vec<_>>(), "scope": "stored", "next_cursor": next})
}

fn transcript_page(
    transcripts: &serde_json::Map<String, Value>,
    params: &Value,
    script: &Script,
    reset_sent: &mut bool,
) -> Value {
    let id = params["session_id"].as_str().unwrap_or_default();
    let Some(rows) = transcripts.get(id).and_then(Value::as_array) else {
        return json!({"session_id": id, "rows": [], "next_cursor": null, "reset": false});
    };
    let mut start = params["cursor"].as_str().and_then(|c| c.parse::<usize>().ok()).unwrap_or(0);
    let mut reset = false;
    if script.reset_once && start > 0 && !*reset_sent {
        *reset_sent = true;
        (start, reset) = (0, true);
    }
    let end = (start + script.rows_page.max(1)).min(rows.len());
    let next = (end < rows.len()).then(|| end.to_string());
    json!({"session_id": id, "rows": rows[start..end], "next_cursor": next, "reset": reset})
}
