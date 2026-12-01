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
        return serve_ws(stream, gateway).await;
    }
    // Consume exactly the head, then the body that its Content-Length announces.
    let head_len = head.find("\r\n\r\n").map_or(head.len(), |end| end + 4);
    let mut consumed = vec![0_u8; head_len];
    stream.read_exact(&mut consumed).await?;
    let mut body = vec![0_u8; content_length(&head)];
    stream.read_exact(&mut body).await?;
    serve_http(stream, &head, &body, &gateway).await
}

/// The `Content-Length` of a request head, capped at 1 MiB; 0 when absent.
fn content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0)
        .min(1 << 20)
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

/// Answers one native HTTP request. Requires a fresh `native-http` ticket and no browser `Origin`. A GET reads the
/// model; any other method is a write, which the admin routes record and answer.
async fn serve_http(
    mut stream: TcpStream,
    head: &str,
    body: &[u8],
    gateway: &Gateway,
) -> std::io::Result<()> {
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split_whitespace();
    let method = request_line.next().unwrap_or("GET").to_owned();
    let target = request_line.next().unwrap_or("/").to_owned();
    let headers: Vec<(String, String)> = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned())))
        .collect();
    let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let path = target.split('?').next().unwrap_or("/").to_owned();
    let query = target.split_once('?').map_or("", |(_, query)| query).to_owned();
    let ticket = header(HTTP_TICKET_HEADER).unwrap_or_default();

    let (status, reply) = if header("origin").is_some() {
        (403, json!({"error": "browser origin refused"}))
    } else if !gateway.tickets.redeem(&ticket, "native-http") {
        (401, json!({"error": "ticket refused"}))
    } else if method == "GET" {
        match model::http_body(&path, &query, &gateway.home) {
            Some(answer) => (200, answer),
            None => (404, json!({"error": "no route"})),
        }
    } else {
        model::admin_write(&gateway.home, &method, &target, &ticket, body)
    };
    let text = reply.to_string();
    let response = format!(
        "HTTP/1.1 {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        status_line(status),
        text.len()
    );
    stream.write_all(response.as_bytes()).await
}

/// The status line of a status code the fake answers with.
fn status_line(status: u16) -> &'static str {
    match status {
        200 => "200 OK",
        400 => "400 Bad Request",
        401 => "401 Unauthorized",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        _ => "500 Internal Server Error",
    }
}

/// Builds a handshake rejection with a plain-text body.
fn reject(status: StatusCode, message: &str) -> ErrorResponse {
    let mut response = ErrorResponse::new(Some(message.to_owned()));
    *response.status_mut() = status;
    response
}
