//! Scripted fake of a `DevTools` endpoint: a WebSocket server on loopback that answers CDP requests from per-method
//! handlers, pushes events and records every request in the order it was received (P4 PB2).

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

/// Capacity of the event broadcast; a connection that falls further behind skips the oldest events.
const EVENT_BUFFER: usize = 256;

/// The answer a scripted handler gives to one request.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// A successful response carrying this `result` value.
    Result(Value),
    /// An error response carrying this message.
    Error(String),
    /// No response at all, so the client sees a timeout.
    Silent,
}

/// A scripted handler. It receives the request `params` (`Value::Null` when absent) and returns the reply.
pub type Handler = fn(Value) -> Reply;

/// What the server pushes to its connections.
#[derive(Clone)]
enum Out {
    /// A serialised event frame.
    Event(String),
    /// Close every open connection.
    Close,
}

type Scripts = Arc<Mutex<HashMap<String, Handler>>>;
type Received = Arc<Mutex<Vec<(String, Value)>>>;

/// A fake `DevTools` endpoint bound to `127.0.0.1` on a random port. Dropping it closes every connection.
pub struct FakeCdp {
    addr: SocketAddr,
    scripts: Scripts,
    received: Received,
    out: broadcast::Sender<Out>,
    accept: JoinHandle<()>,
}

impl FakeCdp {
    /// Binds `127.0.0.1:0` and starts serving. Must be called inside a Tokio runtime.
    #[must_use]
    pub fn start() -> FakeCdp {
        let std_listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap_or_else(|e| panic!("fake CDP bind failed: {e}"));
        let addr = std_listener.local_addr().unwrap_or_else(|e| panic!("fake CDP local_addr failed: {e}"));
        std_listener.set_nonblocking(true).unwrap_or_else(|e| panic!("fake CDP set_nonblocking failed: {e}"));
        let listener = TcpListener::from_std(std_listener)
            .unwrap_or_else(|e| panic!("fake CDP listener conversion failed: {e}"));

        let scripts: Scripts = Arc::new(Mutex::new(HashMap::new()));
        let received: Received = Arc::new(Mutex::new(Vec::new()));
        let (out, _) = broadcast::channel(EVENT_BUFFER);
        let accept =
            tokio::spawn(accept_loop(listener, Arc::clone(&scripts), Arc::clone(&received), out.clone()));
        FakeCdp { addr, scripts, received, out, accept }
    }

    /// The bound address. Always a loopback address.
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The WebSocket URL a client connects to.
    #[must_use]
    pub fn url(&self) -> String {
        format!("ws://{}", self.addr)
    }

    /// Sets the handler for `method`, replacing any earlier one.
    pub fn script(&self, method: &str, handler: Handler) {
        lock(&self.scripts).insert(method.to_owned(), handler);
    }

    /// Pushes an event frame to every connection open at this moment. Connections opened later do not see it.
    #[allow(clippy::needless_pass_by_value)] // the public signature takes ownership, as the spec states
    pub fn emit(&self, event: Value) {
        // No open connection is not an error for the fake: the event is simply not delivered.
        let _ = self.out.send(Out::Event(event.to_string()));
    }

    /// Every request received so far as `(method, params)`, in the order the server read them.
    #[must_use]
    pub fn received(&self) -> Vec<(String, Value)> {
        lock(&self.received).clone()
    }

    /// Closes every open connection. Calling it again, with nothing left open, does nothing.
    pub fn close_all(&self) {
        let _ = self.out.send(Out::Close);
    }
}

impl Drop for FakeCdp {
    fn drop(&mut self) {
        let _ = self.out.send(Out::Close);
        self.accept.abort();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn accept_loop(
    listener: TcpListener,
    scripts: Scripts,
    received: Received,
    out: broadcast::Sender<Out>,
) {
    loop {
        let Ok((stream, _)) = listener.accept().await else { break };
        // Subscribe before the handshake, so an event emitted after the client connected reaches it.
        let rx = out.subscribe();
        tokio::spawn(serve(stream, Arc::clone(&scripts), Arc::clone(&received), rx));
    }
}

async fn serve(stream: TcpStream, scripts: Scripts, received: Received, mut rx: broadcast::Receiver<Out>) {
    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else { return };
    loop {
        tokio::select! {
            incoming = ws.next() => {
                let Some(Ok(msg)) = incoming else { break };
                match msg {
                    Message::Text(text) => {
                        if let Some(reply) = answer(text.as_str(), &scripts, &received)
                            && ws.send(Message::text(reply.to_string())).await.is_err()
                        {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            pushed = rx.recv() => match pushed {
                Ok(Out::Event(text)) => {
                    if ws.send(Message::text(text)).await.is_err() {
                        break;
                    }
                }
                Ok(Out::Close) | Err(broadcast::error::RecvError::Closed) => break,
                Err(broadcast::error::RecvError::Lagged(_)) => {}
            }
        }
    }
    let _ = ws.close(None).await;
}

/// Records one request and builds its response frame; `None` means no frame is sent.
fn answer(text: &str, scripts: &Scripts, received: &Received) -> Option<Value> {
    let request: Value = serde_json::from_str(text).ok()?;
    let id = request.get("id")?.clone();
    let method = request.get("method")?.as_str()?.to_owned();
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    lock(received).push((method.clone(), params.clone()));
    let handler = lock(scripts).get(&method).copied();
    let reply = match handler {
        Some(handler) => handler(params),
        None => Reply::Error(format!("no script for {method}")),
    };
    match reply {
        Reply::Result(result) => Some(json!({"id": id, "result": result})),
        Reply::Error(message) => Some(json!({"id": id, "error": {"code": -32000, "message": message}})),
        Reply::Silent => None,
    }
}
