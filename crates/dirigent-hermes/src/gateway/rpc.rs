//! The task behind a `GatewayClient`: one task owns the socket, matches replies to requests by id, keeps the
//! connection alive with `gateway.ping` and forwards `event` notifications. Nothing here logs request parameters,
//! replies or the subprotocols of the handshake: those carry tickets and user data.

use std::collections::HashMap;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::client::{ClientRequestBuilder, IntoClientRequest};
use tokio_tungstenite::tungstenite::handshake::client::{Request, Response};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::{GatewayEvent, PROTOCOL};
use crate::error::HermesError;

/// The WebSocket the client talks over.
pub(super) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Ids of keep-alive pings start here, far above the ids of calls, so a pong never matches a call.
const PING_ID_BASE: u64 = 1 << 62;
/// One write to the socket may not stall longer than this.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest message accepted from the gateway (a stored transcript page is at most 2 MiB).
const MAX_MESSAGE: usize = 32 << 20;

/// An error answer of the gateway.
#[derive(Debug)]
pub(super) struct Failure {
    pub code: i64,
    pub message: String,
}

/// What a call finally yields.
pub(super) type Reply = Result<Value, Failure>;

/// Work handed to the connection task.
pub(super) enum Command {
    /// Send `frame` and deliver the answer with id `id` to `reply`.
    Request { id: u64, frame: String, reply: oneshot::Sender<Reply> },
}

/// A decoded frame from the gateway.
#[derive(Debug)]
pub(super) enum Inbound {
    Event(GatewayEvent),
    Response {
        id: u64,
        reply: Reply,
    },
    /// The gateway asked us something; we answer that we do not handle it.
    ServerRequest {
        id: Value,
    },
    Ignored,
}

/// Builds the JSON text of one request.
pub(super) fn request_frame(id: u64, method: &str, params: &Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

/// Decodes one text frame. Garbage, truncated JSON and unknown shapes are `Ignored`, never a panic.
pub(super) fn parse_frame(text: &str) -> Inbound {
    let Ok(Value::Object(mut frame)) = serde_json::from_str::<Value>(text) else {
        return Inbound::Ignored;
    };
    let id = frame.remove("id").filter(|id| !id.is_null());
    if let Some(Value::String(method)) = frame.get("method") {
        return match id {
            Some(id) => Inbound::ServerRequest { id },
            None if method == "event" => {
                frame.remove("params").and_then(event_from_params).map_or(Inbound::Ignored, Inbound::Event)
            }
            None => Inbound::Ignored,
        };
    }
    let Some(id) = id.as_ref().and_then(Value::as_u64) else {
        return Inbound::Ignored;
    };
    if let Some(error) = frame.remove("error") {
        let code = error.get("code").and_then(Value::as_i64).unwrap_or_default();
        let message = error.get("message").and_then(Value::as_str).unwrap_or("the gateway reported an error");
        return Inbound::Response { id, reply: Err(Failure { code, message: message.to_owned() }) };
    }
    frame.remove("result").map_or(Inbound::Ignored, |result| Inbound::Response { id, reply: Ok(result) })
}

fn event_from_params(params: Value) -> Option<GatewayEvent> {
    let Value::Object(mut map) = params else { return None };
    let Some(Value::String(kind)) = map.remove("type") else { return None };
    let text = |value: Option<Value>| match value {
        Some(Value::String(text)) => Some(text),
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    };
    let payload = map.remove("payload").unwrap_or(Value::Null);
    // `gateway.ready` names the epoch inside its payload; other events carry it next to `seq`.
    let replay_epoch =
        text(map.remove("replay_epoch")).or_else(|| text(payload.get("replay_epoch").cloned()));
    Some(GatewayEvent {
        kind,
        session_id: text(map.remove("session_id")),
        seq: map.get("seq").and_then(Value::as_u64),
        replay_epoch,
        admission_id: text(map.remove("admission_id")),
        payload,
    })
}

/// Socket settings: a bounded message size, the rest as tungstenite defaults.
pub(super) fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE))
}

/// Builds the upgrade request. No `Origin` header is ever added: the gateway refuses browser origins.
pub(super) fn build_request(url: &str, protocols: &[String]) -> Result<Request, HermesError> {
    let uri: tungstenite::http::Uri =
        url.parse().map_err(|_| HermesError::Protocol("the gateway URL is not valid".into()))?;
    let builder = protocols.iter().fold(ClientRequestBuilder::new(uri), |builder, protocol| {
        builder.with_sub_protocol(protocol.clone())
    });
    builder
        .into_client_request()
        .map_err(|_| HermesError::Protocol("could not build the gateway WebSocket request".into()))
}

/// Maps a handshake failure to a message that never repeats the request (it carries the ticket).
pub(super) fn handshake_error(error: tungstenite::Error) -> HermesError {
    use tungstenite::Error as E;
    match error {
        E::Io(io) => HermesError::Io(io),
        E::Http(response) => match response.status().as_u16() {
            status @ (401 | 403) => {
                HermesError::Ticket(format!("the gateway refused the connection (HTTP {status})"))
            }
            status => {
                HermesError::Protocol(format!("the gateway refused the WebSocket upgrade (HTTP {status})"))
            }
        },
        E::Protocol(tungstenite::error::ProtocolError::SecWebSocketSubProtocolError(_)) => {
            HermesError::Protocol(format!("the gateway did not select the {PROTOCOL} subprotocol"))
        }
        _ => HermesError::Protocol("the WebSocket handshake with the gateway failed".into()),
    }
}

/// The gateway must echo exactly `hermes-gateway-v1`. The echoed text itself is never repeated in the error.
pub(super) fn verify_subprotocol(response: &Response) -> Result<(), HermesError> {
    let echoed: Vec<&str> = response
        .headers()
        .get_all("sec-websocket-protocol")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .collect();
    if echoed == [PROTOCOL] {
        Ok(())
    } else {
        Err(HermesError::Protocol(format!("the gateway did not echo the {PROTOCOL} subprotocol")))
    }
}

/// Reads frames until `gateway.ready` arrives; other frames before it are dropped (nobody subscribes yet).
pub(super) async fn wait_for_ready(socket: &mut Socket) -> Result<GatewayEvent, HermesError> {
    while let Some(frame) = socket.next().await {
        match frame {
            Ok(Message::Text(text)) => {
                if let Inbound::Event(event) = parse_frame(text.as_str())
                    && event.kind == "gateway.ready"
                {
                    return Ok(event);
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    Err(HermesError::Protocol("the gateway closed the connection before sending gateway.ready".into()))
}

/// Why a connection ended, for the debug log only.
type Reason = &'static str;

/// The connection task. It ends when the socket closes, the keep-alive fails, or every `GatewayClient` handle is
/// dropped. Ending drops every waiting call, which then reports `Closed`, and closes the event stream.
pub(super) struct Actor {
    socket: Socket,
    commands: mpsc::Receiver<Command>,
    events: broadcast::Sender<GatewayEvent>,
    pending: HashMap<u64, oneshot::Sender<Reply>>,
    ping_every: Duration,
    ping_seq: u64,
    pinged: bool,
    heard: bool,
}

impl Actor {
    pub(super) fn new(
        socket: Socket,
        commands: mpsc::Receiver<Command>,
        events: broadcast::Sender<GatewayEvent>,
        ping_every: Duration,
    ) -> Self {
        Self {
            socket,
            commands,
            events,
            pending: HashMap::new(),
            ping_every,
            ping_seq: 0,
            pinged: false,
            heard: false,
        }
    }

    /// Runs the connection until it ends.
    pub(super) async fn run(mut self) {
        let mut ticker = tokio::time::interval_at(Instant::now() + self.ping_every, self.ping_every);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let reason: Reason = loop {
            tokio::select! {
                incoming = self.socket.next() => match incoming {
                    Some(Ok(message)) => {
                        if let Some(reason) = self.on_message(message).await {
                            break reason;
                        }
                    }
                    Some(Err(_)) => break "the connection failed",
                    None => break "the gateway closed the connection",
                },
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        let _ = tokio::time::timeout(WRITE_TIMEOUT, self.socket.close(None)).await;
                        break "every client handle was dropped";
                    };
                    if !self.on_command(command).await {
                        break "writing to the gateway failed";
                    }
                }
                _ = ticker.tick() => {
                    if let Some(reason) = self.on_tick().await {
                        break reason;
                    }
                }
            }
        };
        tracing::debug!(reason, pending = self.pending.len(), "gateway connection ended");
    }

    async fn on_message(&mut self, message: Message) -> Option<Reason> {
        self.heard = true;
        match message {
            Message::Text(text) => self.on_text(text.as_str()).await,
            Message::Close(_) => Some("the gateway closed the connection"),
            _ => None,
        }
    }

    async fn on_text(&mut self, text: &str) -> Option<Reason> {
        match parse_frame(text) {
            Inbound::Event(event) => {
                // No subscriber is not an error; a lagging one skips events on its own side.
                let _ = self.events.send(event);
                None
            }
            Inbound::Response { id, reply } => {
                if let Some(waiter) = self.pending.remove(&id) {
                    let _ = waiter.send(reply);
                }
                None
            }
            Inbound::ServerRequest { id } => {
                let refusal = json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": {"code": -32601, "message": "this client does not handle requests from the gateway"},
                });
                self.send(refusal.to_string()).await.err()
            }
            Inbound::Ignored => None,
        }
    }

    async fn on_command(&mut self, command: Command) -> bool {
        let Command::Request { id, frame, reply } = command;
        self.pending.insert(id, reply);
        self.send(frame).await.is_ok()
    }

    /// Sends a `gateway.ping`; ends the connection when the previous one drew no frame at all.
    async fn on_tick(&mut self) -> Option<Reason> {
        if self.pinged && !self.heard {
            return Some("the gateway did not answer a keep-alive ping");
        }
        // Calls that timed out or were dropped no longer wait; forget their ids.
        self.pending.retain(|_, waiter| !waiter.is_closed());
        self.ping_seq += 1;
        self.pinged = true;
        self.heard = false;
        self.send(request_frame(PING_ID_BASE + self.ping_seq, "gateway.ping", &json!({}))).await.err()
    }

    async fn send(&mut self, frame: String) -> Result<(), Reason> {
        match tokio::time::timeout(WRITE_TIMEOUT, self.socket.send(Message::Text(frame.into()))).await {
            Ok(Ok(())) => Ok(()),
            _ => Err("writing to the gateway failed"),
        }
    }
}
