//! Client side of the `dirigent` CLI: HTTP/1.1 calls and the event WebSocket over plain TCP (no TLS in this build).
//!
//! The server authenticates with the `dirigent_session` cookie from `POST /api/v1/pair`, and every POST needs the CSRF
//! value from `POST /api/v1/bootstrap` in the `x-dirigent-csrf` header (`dirigent-server::guard`). The access token
//! is sent only in the pairing body. It is never printed, and the session cookie is kept in a zeroizing buffer.

use std::fmt::Write as _;

use dirigent_protocol::api::PairRequest;
use dirigent_protocol::ws::{ClientMessage, ServerMessage};
use dirigent_protocol::{CSRF_HEADER, SESSION_COOKIE, routes};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::{HeaderValue, header};
use tokio_tungstenite::{WebSocketStream, client_async};
use url::Url;
use zeroize::Zeroizing;

use crate::token::CliToken;

/// Largest HTTP reply read, in bytes.
const MAX_REPLY: u64 = 1 << 20;

/// The event WebSocket of one session of this client.
pub type Events = WebSocketStream<TcpStream>;

/// Errors talking to the server. Messages never include the token or the cookie.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The TCP connection failed.
    #[error("cannot reach the server: {0}")]
    Unreachable(#[source] std::io::Error),
    /// The server refused the access token (HTTP 401).
    #[error("the server rejected the access token")]
    Rejected,
    /// The event stream ended before the turn did.
    #[error("the event stream closed before the turn ended")]
    Closed,
    /// Any other unexpected reply or framing error.
    #[error("server error: {0}")]
    Server(String),
}

/// One HTTP reply, read to the end of the connection.
struct Reply {
    status: u16,
    set_cookie: Option<String>,
    body: Vec<u8>,
}

/// An authenticated session with the server: the cookie and CSRF value from pairing and bootstrap.
pub struct Session {
    base: Url,
    cookie: Zeroizing<String>,
    csrf: String,
}

#[derive(Deserialize)]
struct Bootstrap {
    csrf_token: String,
}

fn server_err<E: std::fmt::Display>(err: E) -> ClientError {
    ClientError::Server(err.to_string())
}

/// Host to connect to (brackets removed for IPv6) and port of a URL.
fn endpoint(url: &Url) -> Result<(String, u16), ClientError> {
    let host = url.host_str().ok_or_else(|| ClientError::Server("server URL has no host".to_owned()))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| ClientError::Server("server URL has no port".to_owned()))?;
    Ok((host.trim_matches(|c| c == '[' || c == ']').to_owned(), port))
}

fn check(reply: &Reply) -> Result<(), ClientError> {
    match reply.status {
        200..=299 => Ok(()),
        401 => Err(ClientError::Rejected),
        code => Err(ClientError::Server(format!("server returned HTTP {code}"))),
    }
}

/// Parses an HTTP/1.1 reply read until the connection closed. Chunked bodies are refused.
fn parse_reply(raw: &[u8]) -> Result<Reply, ClientError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| ClientError::Server("malformed HTTP reply".to_owned()))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| ClientError::Server("malformed status line".to_owned()))?;
    let mut set_cookie = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(ClientError::Server("chunked HTTP replies are not supported".to_owned()));
        }
        if name.eq_ignore_ascii_case("set-cookie") && set_cookie.is_none() {
            let pair = value.trim().split(';').next().unwrap_or_default();
            set_cookie =
                pair.strip_prefix(SESSION_COOKIE).and_then(|rest| rest.strip_prefix('=')).map(str::to_owned);
        }
    }
    Ok(Reply { status, set_cookie, body: raw[split + 4..].to_vec() })
}

/// Sends one POST with `headers` and `body` to `route` on a new connection and returns the reply.
async fn post(base: &Url, route: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Reply, ClientError> {
    let url = base.join(route).map_err(server_err)?;
    let (host, port) = endpoint(&url)?;
    let mut tcp = TcpStream::connect((host.as_str(), port)).await.map_err(ClientError::Unreachable)?;
    let mut head = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
        url.path(),
        url.authority(),
        body.len()
    );
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    tcp.write_all(head.as_bytes()).await.map_err(ClientError::Unreachable)?;
    tcp.write_all(body).await.map_err(ClientError::Unreachable)?;
    let mut raw = Vec::new();
    (&mut tcp).take(MAX_REPLY + 1).read_to_end(&mut raw).await.map_err(ClientError::Unreachable)?;
    parse_reply(&raw)
}

impl Session {
    /// Pairs with the server using the token, then fetches the CSRF value with `bootstrap`.
    pub async fn open(base: Url, token: &CliToken) -> Result<Self, ClientError> {
        let pair =
            serde_json::to_vec(&PairRequest { token: token.expose().to_owned() }).map_err(server_err)?;
        let reply = post(&base, routes::PAIR, &[], &pair).await?;
        check(&reply)?;
        let cookie = Zeroizing::new(
            reply
                .set_cookie
                .ok_or_else(|| ClientError::Server("pairing returned no session cookie".to_owned()))?,
        );
        let cookie_header = Zeroizing::new(format!("{SESSION_COOKIE}={}", cookie.as_str()));
        let reply = post(&base, routes::BOOTSTRAP, &[("Cookie", cookie_header.as_str())], b"{}").await?;
        check(&reply)?;
        let boot: Bootstrap = serde_json::from_slice(&reply.body).map_err(server_err)?;
        Ok(Self { base, cookie, csrf: boot.csrf_token })
    }

    /// Calls a POST route with a JSON body and decodes the JSON reply.
    pub async fn call<B: Serialize, R: DeserializeOwned>(
        &self,
        route: &str,
        body: &B,
    ) -> Result<R, ClientError> {
        let bytes = serde_json::to_vec(body).map_err(server_err)?;
        let cookie_header = Zeroizing::new(format!("{SESSION_COOKIE}={}", self.cookie.as_str()));
        let reply = post(
            &self.base,
            route,
            &[("Cookie", cookie_header.as_str()), (CSRF_HEADER, self.csrf.as_str())],
            &bytes,
        )
        .await?;
        check(&reply)?;
        serde_json::from_slice(&reply.body).map_err(server_err)
    }

    /// Opens the event WebSocket with the session cookie. The first message is `Hello`.
    pub async fn events(&self) -> Result<Events, ClientError> {
        let (host, port) = endpoint(&self.base)?;
        let tcp = TcpStream::connect((host.as_str(), port)).await.map_err(ClientError::Unreachable)?;
        let mut request = format!("ws://{}{}", self.base.authority(), routes::EVENTS)
            .into_client_request()
            .map_err(server_err)?;
        let cookie = HeaderValue::from_str(&format!("{SESSION_COOKIE}={}", self.cookie.as_str()))
            .map_err(server_err)?;
        request.headers_mut().insert(header::COOKIE, cookie);
        let (ws, _) = client_async(request, tcp).await.map_err(server_err)?;
        Ok(ws)
    }
}

/// Next server message of the stream. `Ok(None)` when the stream closed. Non-text frames are skipped; a text frame
/// that is not a `ServerMessage` is an error.
pub async fn next_message(events: &mut Events) -> Result<Option<ServerMessage>, ClientError> {
    while let Some(frame) = events.next().await {
        match frame {
            Ok(Message::Text(text)) => {
                return serde_json::from_str::<ServerMessage>(&text)
                    .map(Some)
                    .map_err(|_| ClientError::Server("malformed event frame".to_owned()));
            }
            Ok(Message::Close(_)) | Err(_) => return Ok(None),
            Ok(_) => {}
        }
    }
    Ok(None)
}

/// Reads the `Hello` message and returns its `server_seq`.
pub async fn read_hello(events: &mut Events) -> Result<u64, ClientError> {
    match next_message(events).await? {
        Some(ServerMessage::Hello { server_seq, .. }) => Ok(server_seq),
        Some(_) => Err(ClientError::Server("the first event message was not hello".to_owned())),
        None => Err(ClientError::Closed),
    }
}

/// Asks the server to send only events after `since`, so the turn's events are not missed and old ones are not replayed.
pub async fn send_resume(events: &mut Events, since: u64) -> Result<(), ClientError> {
    let text = serde_json::to_string(&ClientMessage::Resume { since }).map_err(server_err)?;
    events.send(Message::Text(text.into())).await.map_err(server_err)
}
