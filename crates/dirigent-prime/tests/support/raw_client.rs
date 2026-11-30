//! Raw JSONL client for the Prime supervisor socket. It records every frame with its direction.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

/// Direction of a recorded frame, from the client's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Frame the daemon sent.
    In,
    /// Frame the client sent.
    Out,
}

/// Client that speaks the envelope protocol and keeps a log of every frame.
pub struct RawClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    log: Vec<(Direction, Value)>,
    next_id: u64,
    client_id: String,
}

impl RawClient {
    /// Connects and reads the server's `daemon_hello`, which the server sends first.
    pub async fn connect(socket: &Path) -> std::io::Result<Self> {
        let stream = UnixStream::connect(socket).await?;
        let (read, write) = stream.into_split();
        let mut client = Self {
            reader: BufReader::new(read),
            writer: write,
            log: Vec::new(),
            next_id: 1,
            client_id: "dirigent-prime-test".to_owned(),
        };
        let hello = client.read_frame().await?.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "daemon closed before its hello")
        })?;
        client.log.push((Direction::In, hello));
        Ok(client)
    }

    /// Sends a command wrapped in the protocol envelope and returns the matching `response` frame.
    /// Frames that are not the response (events, roster pushes) are logged and skipped.
    pub async fn request(&mut self, command: Value) -> Value {
        let id = format!("c_{}", self.next_id);
        self.next_id += 1;
        let frame = json!({
            "type": "command",
            "id": id,
            "protocol": { "name": "prime-agent.daemon", "version": 7 },
            "clientId": self.client_id,
            "command": command,
        });
        self.send(frame).await.expect("write command");
        let wanted = id.clone();
        let mut found = self
            .until(
                move |f| f.get("type") == Some(&json!("response")) && f.get("id") == Some(&json!(wanted)),
                Duration::from_secs(30),
            )
            .await;
        found.pop().unwrap_or_else(|| panic!("no response to command {id}"))
    }

    /// Reads frames until `pred` matches or `timeout` passes. Returns every frame read, the match last.
    pub async fn until(&mut self, pred: impl Fn(&Value) -> bool, timeout: Duration) -> Vec<Value> {
        let mut seen = Vec::new();
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(read) = tokio::time::timeout(remaining, self.read_frame()).await else {
                break;
            };
            let Ok(Some(frame)) = read else {
                break;
            };
            self.log.push((Direction::In, frame.clone()));
            let done = pred(&frame);
            seen.push(frame);
            if done {
                break;
            }
        }
        seen
    }

    /// Returns the recorded frames and empties the log.
    pub fn take_log(&mut self) -> Vec<(Direction, Value)> {
        std::mem::take(&mut self.log)
    }

    async fn send(&mut self, frame: Value) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(&frame).map_err(std::io::Error::other)?;
        line.push(b'\n');
        self.writer.write_all(&line).await?;
        self.log.push((Direction::Out, frame));
        Ok(())
    }

    async fn read_frame(&mut self) -> std::io::Result<Option<Value>> {
        let mut line = String::new();
        loop {
            line.clear();
            if self.reader.read_line(&mut line).await? == 0 {
                return Ok(None);
            }
            if let Ok(value) = serde_json::from_str::<Value>(line.trim_end()) {
                return Ok(Some(value));
            }
        }
    }
}
