//! Fake gateway on `127.0.0.1`: one listener serving the WebSocket JSON-RPC at `/api/ws` and the native HTTP routes.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;

use crate::model;
use crate::tickets::TicketStore;

/// Subprotocol the server echoes, and the prefix of the ticket subprotocol.
const PROTOCOL: &str = "hermes-gateway-v1";
const TICKET_PREFIX: &str = "hermes-gateway-ticket.";
const HTTP_TICKET_HEADER: &str = "x-hermes-gateway-ticket";

/// State shared by every connection of one fake gateway.
pub struct Gateway {
    /// The temp `HERMES_HOME` the model is seeded from.
    pub home: PathBuf,
    /// Tickets issued by `gateway tickets` and `gateway attach`.
    pub tickets: TicketStore,
}

/// Binds `127.0.0.1:0` and serves connections until the process exits. Returns the bound address.
///
/// # Errors
/// Returns an error if the listener cannot be bound.
pub async fn bind(gateway: Arc<Gateway>) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let gateway = gateway.clone();
            tokio::spawn(async move {
                let _ = handle(stream, gateway).await;
            });
        }
    });
    Ok(addr)
}

/// Reads the request head without consuming it, so the WebSocket handshake can still read it.
async fn peek_head(stream: &TcpStream) -> std::io::Result<String> {
    let mut buf = vec![0_u8; 8192];
    loop {
        let n = stream.peek(&mut buf).await?;
        let text = String::from_utf8_lossy(&buf[..n]).into_owned();
        if text.contains("\r\n\r\n") || n == buf.len() || n == 0 {
            return Ok(text);
        }
        stream.readable().await?;
    }
}

/// Serves one connection: WebSocket when the request asks for an upgrade, otherwise one HTTP exchange.
async fn handle(mut stream: TcpStream, gateway: Arc<Gateway>) -> std::io::Result<()> {
    let head = peek_head(&stream).await?;
    if head.to_ascii_lowercase().contains("upgrade: websocket") {
        serve_ws(stream, gateway).await
    } else {
        let mut consumed = vec![0_u8; head.len().min(8192)];
        stream.read_exact(&mut consumed).await?;
        serve_http(stream, &head, &gateway).await
    }
}

/// Accepts the WebSocket upgrade, checking the subprotocols and the ticket, then answers JSON-RPC.
// The handshake error type is fixed by tungstenite's `Callback` trait, so it cannot be boxed here.
#[allow(clippy::result_large_err)]
async fn serve_ws(stream: TcpStream, gateway: Arc<Gateway>) -> std::io::Result<()> {
    let check = {
        let gateway = gateway.clone();
        move |request: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
            if request.headers().contains_key("origin") {
                return Err(reject(StatusCode::FORBIDDEN, "browser origin refused"));
            }
            let protocols: Vec<String> = request
                .headers()
                .get_all("sec-websocket-protocol")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(',').map(|p| p.trim().to_owned()).collect::<Vec<_>>())
                .collect();
            let ticket = protocols.iter().find_map(|p| p.strip_prefix(TICKET_PREFIX));
            let Some(ticket) = ticket else {
                return Err(reject(StatusCode::UNAUTHORIZED, "ticket missing"));
            };
            if !gateway.tickets.redeem(ticket, "interactive") {
                return Err(reject(StatusCode::UNAUTHORIZED, "ticket refused"));
            }
            if !protocols.iter().any(|p| p == PROTOCOL) {
                return Err(reject(StatusCode::BAD_REQUEST, "subprotocol missing"));
            }
            response.headers_mut().insert(
                "sec-websocket-protocol",
                PROTOCOL.parse().map_err(|_| reject(StatusCode::INTERNAL_SERVER_ERROR, "header"))?,
            );
            Ok(response)
        }
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(stream, check).await else {
        return Ok(());
    };
    ws.send(Message::Text(
        json!({"method": "event", "params": {"type": "gateway.ready", "payload": {}}}).to_string().into(),
    ))
    .await
    .map_err(std::io::Error::other)?;
    while let Some(Ok(message)) = ws.next().await {
        if let Message::Text(text) = message {
            let reply = rpc_reply(&text, &gateway);
            ws.send(Message::Text(reply.into())).await.map_err(std::io::Error::other)?;
        }
    }
    Ok(())
}

/// Builds one JSON-RPC reply. Unknown methods and unknown parameter keys get the out-of-sync error 4001.
#[must_use]
pub fn rpc_reply(text: &str, gateway: &Gateway) -> String {
    let Ok(request) = serde_json::from_str::<Value>(text) else {
        return json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})
            .to_string();
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request.get("method").and_then(Value::as_str).unwrap_or_default();
    let Some(allowed) = model::accepted_keys(method) else {
        return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown method"}})
            .to_string();
    };
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    let unknown = params.as_object().is_some_and(|map| map.keys().any(|k| !allowed.contains(&k.as_str())));
    if unknown {
        return json!({"jsonrpc": "2.0", "id": id, "error": {"code": 4001, "message": "client and backend out of sync"}}).to_string();
    }
    let result = match method {
        "runtime.describe" => model::runtime_description(),
        "profiles.list" => model::profiles_result(&gateway.home),
        "subagent.list" => model::subagent_list(&gateway.home),
        "subagent.steer" | "subagent.interrupt" => model::subagent_action(&gateway.home, method, &params),
        _ => json!({}),
    };
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

/// Answers one native HTTP request. Requires a fresh `native-http` ticket and no browser `Origin`.
async fn serve_http(mut stream: TcpStream, head: &str, gateway: &Gateway) -> std::io::Result<()> {
    let mut lines = head.split("\r\n");
    let target = lines.next().unwrap_or_default().split_whitespace().nth(1).unwrap_or("/").to_owned();
    let headers: Vec<(String, String)> = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned())))
        .collect();
    let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let path = target.split('?').next().unwrap_or("/").to_owned();

    let (status, body) = if header("origin").is_some() {
        ("403 Forbidden", json!({"error": "browser origin refused"}))
    } else if !header(HTTP_TICKET_HEADER).is_some_and(|t| gateway.tickets.redeem(&t, "native-http")) {
        ("401 Unauthorized", json!({"error": "ticket refused"}))
    } else {
        match model::http_body(&path, &gateway.home) {
            Some(body) => ("200 OK", body),
            None => ("404 Not Found", json!({"error": "no route"})),
        }
    };
    let text = body.to_string();
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    stream.write_all(response.as_bytes()).await
}

/// Builds a handshake rejection with a plain-text body.
fn reject(status: StatusCode, message: &str) -> ErrorResponse {
    let mut response = ErrorResponse::new(Some(message.to_owned()));
    *response.status_mut() = status;
    response
}
