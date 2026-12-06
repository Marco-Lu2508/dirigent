//! Request/response multiplexing over one `DevTools` WebSocket (P4 PB1).
//!
//! A writer task owns the sink and drains a bounded queue of outgoing frames; a reader task owns the stream, matches
//! responses to waiting callers by id and fans events out on a broadcast channel. No lock is held across an await.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::stream::{SplitSink, SplitStream};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::frames::{CdpEvent, Incoming, parse_frame};
use crate::error::BrowserError;

/// Largest frame or message the client accepts from the browser, in bytes.
pub const MAX_FRAME_BYTES: usize = 16 << 20;
/// Request timeout used by [`CdpClient::connect`].
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
/// Frames queued for the writer before `send` waits for room.
const WRITE_QUEUE: usize = 256;
/// Capacity of the event broadcast; a subscriber further behind skips the oldest events.
const EVENT_BUFFER: usize = 256;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Reply = oneshot::Sender<Result<Value, BrowserError>>;

/// Requests waiting for an answer, and whether the connection is still open.
#[derive(Default)]
struct State {
    pending: HashMap<u64, Reply>,
    closed: bool,
}

struct Inner {
    outgoing: mpsc::Sender<String>,
    events: broadcast::Sender<CdpEvent>,
    state: Arc<Mutex<State>>,
    next_id: AtomicU64,
    timeout: Duration,
    tasks: Vec<AbortHandle>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// A `DevTools` connection. Cloning shares the connection; dropping the last clone stops its tasks.
#[derive(Clone)]
pub struct CdpClient {
    inner: Arc<Inner>,
}

impl CdpClient {
    /// Connects to a `DevTools` WebSocket with the default request timeout of [`DEFAULT_TIMEOUT`].
    ///
    /// # Errors
    ///
    /// Returns [`BrowserError::Cdp`] when the WebSocket handshake fails.
    pub async fn connect(ws_url: &str) -> Result<Self, BrowserError> {
        Self::connect_with_timeout(ws_url, DEFAULT_TIMEOUT).await
    }

    /// Connects to a `DevTools` WebSocket; every request gives up after `timeout`.
    ///
    /// # Errors
    ///
    /// Returns [`BrowserError::Cdp`] when the WebSocket handshake fails.
    pub async fn connect_with_timeout(ws_url: &str, timeout: Duration) -> Result<Self, BrowserError> {
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME_BYTES))
            .max_frame_size(Some(MAX_FRAME_BYTES));
        let (socket, _) = tokio_tungstenite::connect_async_with_config(ws_url, Some(config), false)
            .await
            .map_err(|e| BrowserError::Cdp(format!("connect failed: {e}")))?;
        let (sink, stream) = socket.split();
        let state = Arc::new(Mutex::new(State::default()));
        let (outgoing, queue) = mpsc::channel(WRITE_QUEUE);
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let writer = tokio::spawn(write_loop(sink, queue));
        let reader =
            tokio::spawn(read_loop(stream, Arc::clone(&state), events.clone(), writer.abort_handle()));
        let tasks = vec![writer.abort_handle(), reader.abort_handle()];
        Ok(Self {
            inner: Arc::new(Inner { outgoing, events, state, next_id: AtomicU64::new(1), timeout, tasks }),
        })
    }

    /// Sends one request and waits for its response. `session` routes it to an attached target.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Timeout`] when no answer arrives in time; [`BrowserError::Cdp`] when the connection is closed
    /// or the browser answers with an error.
    pub async fn send(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Value, BrowserError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = oneshot::channel();
        {
            let mut state = lock(&self.inner.state);
            if state.closed {
                return Err(connection_closed());
            }
            state.pending.insert(id, reply);
        }
        let frame = request_frame(id, method, &params, session).to_string();
        let outcome =
            tokio::time::timeout(self.inner.timeout, exchange(&self.inner.outgoing, frame, answer)).await;
        lock(&self.inner.state).pending.remove(&id);
        outcome.unwrap_or(Err(BrowserError::Timeout))
    }

    /// Receives every event the browser pushes from now on. A receiver that falls behind skips the oldest events.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.inner.events.subscribe()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn connection_closed() -> BrowserError {
    BrowserError::Cdp("connection closed".to_owned())
}

fn request_frame(id: u64, method: &str, params: &Value, session: Option<&str>) -> Value {
    let mut frame = json!({"id": id, "method": method, "params": params});
    if let (Some(session), Some(obj)) = (session, frame.as_object_mut()) {
        obj.insert("sessionId".to_owned(), Value::String(session.to_owned()));
    }
    frame
}

/// Queues the frame and waits for the reply; the caller wraps this in the request timeout.
async fn exchange(
    outgoing: &mpsc::Sender<String>,
    frame: String,
    answer: oneshot::Receiver<Result<Value, BrowserError>>,
) -> Result<Value, BrowserError> {
    if outgoing.send(frame).await.is_err() {
        return Err(connection_closed());
    }
    answer.await.unwrap_or_else(|_| Err(connection_closed()))
}

async fn write_loop(mut sink: SplitSink<Socket, Message>, mut queue: mpsc::Receiver<String>) {
    while let Some(text) = queue.recv().await {
        if let Err(e) = sink.send(Message::text(text)).await {
            tracing::debug!(error = %e, "CDP write failed; writer stops");
            break;
        }
    }
}

async fn read_loop(
    mut stream: SplitStream<Socket>,
    state: Arc<Mutex<State>>,
    events: broadcast::Sender<CdpEvent>,
    writer: AbortHandle,
) {
    while let Some(next) = stream.next().await {
        let text = match next {
            Ok(Message::Text(text)) => text,
            Ok(Message::Close(_)) => break,
            Ok(_) => continue,
            Err(e) => {
                tracing::debug!(error = %e, "CDP read failed; connection closes");
                break;
            }
        };
        match parse_frame(text.as_str()) {
            Ok(Incoming::Response { id, result }) => deliver(&state, id, result),
            // A send to a broadcast with no receivers is not an error for the reader.
            Ok(Incoming::Event(event)) => {
                let _ = events.send(event);
            }
            Err(e) => tracing::warn!(error = %e, "dropping unusable CDP frame"),
        }
    }
    close_pending(&state);
    writer.abort();
}

fn deliver(state: &Mutex<State>, id: u64, result: Result<Value, BrowserError>) {
    let waiter = lock(state).pending.remove(&id);
    if let Some(reply) = waiter {
        let _ = reply.send(result);
    } else {
        tracing::debug!(id, "CDP response for unknown or expired id dropped");
    }
}

/// Marks the connection closed and fails every request still waiting on it.
fn close_pending(state: &Mutex<State>) {
    let drained: Vec<Reply> = {
        let mut state = lock(state);
        state.closed = true;
        state.pending.drain().map(|(_, reply)| reply).collect()
    };
    for reply in drained {
        let _ = reply.send(Err(connection_closed()));
    }
}
