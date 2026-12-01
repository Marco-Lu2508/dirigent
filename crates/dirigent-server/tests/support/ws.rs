//! WebSocket helper for the transport tests: connects, reads `hello`, optionally resumes, and waits for frames.

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use super::{Client, TestServer};

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Longest a single frame may take to arrive before a test gives up.
/// Generous on purpose: under parallel builds the CI machine stalls for seconds (memory and IO pressure at the
/// cgroup limit), and a wait that only bounds a hang should never turn a stall into a failure.
pub const FRAME_WAIT: Duration = Duration::from_secs(30);

/// One connection to the event stream. Frames are JSON objects as the server sends them.
pub struct Events {
    ws: Ws,
    /// The sequence number from `hello`.
    pub server_seq: u64,
}

impl Events {
    /// Pairs a fresh client with `server`, connects to the event stream, reads `hello`, and sends
    /// `resume { since }` when `since` is given. Events published before the call are only seen through a resume.
    pub async fn open(server: &TestServer, since: Option<u64>) -> Self {
        let client = Client::pair(server).await;
        let mut request = server.ws_url().into_client_request().expect("request");
        request.headers_mut().insert("cookie", client.cookie.parse().expect("cookie header"));
        let (ws, _) = tokio_tungstenite::connect_async(request).await.expect("connect");
        let mut events = Self { ws, server_seq: 0 };
        let hello = events.next().await;
        assert_eq!(hello["type"], "hello", "the first frame is hello: {hello}");
        events.server_seq = hello["server_seq"].as_u64().expect("server_seq");
        if let Some(since) = since {
            events.send(&json!({ "type": "resume", "since": since })).await;
        }
        events
    }

    /// Sends one client message as a text frame.
    pub async fn send(&mut self, msg: &Value) {
        self.ws.send(Message::Text(msg.to_string().into())).await.expect("send");
    }

    /// The next frame, parsed. Panics after [`FRAME_WAIT`] or when the socket closes.
    pub async fn next(&mut self) -> Value {
        let frame = tokio::time::timeout(FRAME_WAIT, self.read_frame())
            .await
            .unwrap_or_else(|_| panic!("no frame within {FRAME_WAIT:?}"));
        frame.unwrap_or_else(|| panic!("the event stream closed"))
    }

    /// The next text frame as JSON, skipping control frames. `None` once the socket is closed.
    async fn read_frame(&mut self) -> Option<Value> {
        loop {
            match self.ws.next().await? {
                Ok(Message::Text(text)) => {
                    return Some(serde_json::from_str(text.as_str()).expect("json frame"));
                }
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    /// Reads frames until `pred` holds and returns that frame. Frames that do not match are skipped.
    ///
    /// # Panics
    ///
    /// Panics with a message naming `what` if no matching frame arrives within `timeout`.
    pub async fn wait_for(&mut self, what: &str, pred: impl Fn(&Value) -> bool, timeout: Duration) -> Value {
        // The kinds of the frames skipped while waiting, so a timeout shows what arrived instead.
        let mut skipped: Vec<String> = Vec::new();
        let search = async {
            loop {
                let frame = self.read_frame().await;
                match frame {
                    Some(frame) if pred(&frame) => return Some(frame),
                    Some(frame) => skipped.push(frame_summary(&frame)),
                    None => return None,
                }
            }
        };
        let Ok(outcome) = tokio::time::timeout(timeout, search).await else {
            let tail = skipped.len().saturating_sub(12);
            panic!(
                "timed out after {timeout:?} waiting for {what}; skipped frames (last 12): {:?}",
                &skipped[tail..]
            );
        };
        outcome.unwrap_or_else(|| panic!("the event stream closed while waiting for {what}"))
    }
}

/// A short description of a frame for timeout messages: its event kind and, for state changes, the state.
fn frame_summary(frame: &Value) -> String {
    let kind = frame["event"]["kind"]["type"].as_str().or_else(|| frame["type"].as_str()).unwrap_or("?");
    match frame["event"]["kind"]["data"]["state"].as_str() {
        Some(state) => format!("{kind}:{state}"),
        None => kind.to_owned(),
    }
}
