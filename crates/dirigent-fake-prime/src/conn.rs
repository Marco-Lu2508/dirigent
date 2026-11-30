//! One client connection: `daemon_hello`, envelope checks, dispatch, and the
//! pushed frames the connection is subscribed to.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedWriteHalf;
use tokio::sync::broadcast::error::RecvError;

use crate::handlers::{dispatch, error_frame};
use crate::state::{ConnEvent, Shared, lock};

/// Prime's protocol name and the only version this fake speaks for commands.
const PROTOCOL_NAME: &str = "prime-agent.daemon";
const PROTOCOL_VERSION: u64 = 7;

/// Per-connection state.
#[derive(Debug, Default)]
pub struct ConnState {
    /// Client id announced in `daemon_hello`.
    pub client_id: String,
    /// Active session ids this connection is attached to.
    pub attached: HashSet<String>,
    /// Whether the connection subscribed to roster pushes.
    pub roster: bool,
}

/// Serves one client until it disconnects or a `Drop` fault arrives.
pub async fn serve(stream: UnixStream, shared: Arc<Shared>, index: u64) {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut events = shared.events.subscribe();
    let mut conn = ConnState { client_id: format!("fake-client-{index}"), ..ConnState::default() };
    let hello = hello_frame(&shared, &conn.client_id);
    if write_event(&shared, &mut write, &hello).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let responses = handle_line(&shared, &mut conn, &line).await;
                let mut failed = false;
                for frame in responses {
                    if write_response(&shared, &mut write, &frame).await.is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
            event = events.recv() => {
                let frame = match event {
                    Ok(ConnEvent::Drop) | Err(RecvError::Closed) => break,
                    Ok(ConnEvent::All(frame)) => frame,
                    Ok(ConnEvent::Roster(frame)) if conn.roster => frame,
                    Ok(ConnEvent::Session(active, frame)) if conn.attached.contains(&active) => frame,
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                };
                if write_event(&shared, &mut write, &frame).await.is_err() {
                    break;
                }
            }
        }
    }
    let _ = write.shutdown().await;
}

/// Parses one line and returns the response frames for it.
async fn handle_line(shared: &Arc<Shared>, conn: &mut ConnState, line: &str) -> Vec<Value> {
    let value: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => {
            return vec![error_frame(None, None, &format!("Invalid daemon command: invalid JSON: {error}"))];
        }
    };
    lock(&shared.received).push(value.clone());
    match check_envelope(&value) {
        Ok((id, command)) => dispatch(shared, conn, &id, command).await,
        Err(message) => vec![error_frame(value.get("id").cloned(), None, &message)],
    }
}

/// Checks the envelope rules Prime enforces and returns the envelope id and command.
///
/// Bare commands and envelopes whose protocol is not exactly `prime-agent.daemon`
/// version 7 are refused with Prime's "require protocol" message.
fn check_envelope(value: &Value) -> Result<(Value, &Value), String> {
    let too_old = format!("Daemon commands require protocol {PROTOCOL_VERSION} or newer");
    if value.get("type").and_then(Value::as_str) != Some("command") {
        return Err(too_old);
    }
    let protocol = value.get("protocol");
    let name = protocol.and_then(|p| p.get("name")).and_then(Value::as_str);
    let version = protocol.and_then(|p| p.get("version")).and_then(Value::as_u64);
    if name != Some(PROTOCOL_NAME) || version != Some(PROTOCOL_VERSION) {
        return Err(too_old);
    }
    let id = value
        .get("id")
        .filter(|id| id.is_string())
        .cloned()
        .ok_or_else(|| "Invalid daemon command: command envelope is missing id".to_string())?;
    let command = value
        .get("command")
        .filter(|c| c.is_object())
        .ok_or_else(|| "Invalid daemon command: command envelope is missing command".to_string())?;
    Ok((id, command))
}

/// The `daemon_hello` frame, with overrides from the scenario.
fn hello_frame(shared: &Shared, client_id: &str) -> Value {
    let socket = shared.socket.display().to_string();
    json!({
        "type": "daemon_hello",
        "appVersion": "0.10.5",
        "clientId": client_id,
        "protocol": {"name": PROTOCOL_NAME, "version": shared.scenario.hello.version.unwrap_or(PROTOCOL_VERSION)},
        "runtime": {"buildId": "pa-daemon-rs-0.10.5", "executablePath": "fake-prime"},
        "schemaId": "protocol-7-schema-30-8e4b17c2a9f5",
        "schemaRevision": 30,
        "serverCapabilities": shared.scenario.hello_capabilities(),
        "socketPath": socket,
        "supervisorGeneration": "sup:fake",
        "supervisorOwnerToken": "fake-owner",
        "supervisorPid": std::process::id(),
        "supervisorProcessStartId": "proc:fake",
        "supervisorSocketPath": socket,
        "updateResume": {"complete": true},
    })
}

/// Writes a response frame, after the slow-reply delay if one is set.
async fn write_response(shared: &Shared, write: &mut OwnedWriteHalf, frame: &Value) -> std::io::Result<()> {
    let delay = lock(&shared.control).slow;
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    write_frame(shared, write, frame).await
}

/// Writes a pushed frame without delay.
async fn write_event(shared: &Shared, write: &mut OwnedWriteHalf, frame: &Value) -> std::io::Result<()> {
    write_frame(shared, write, frame).await
}

/// Writes one JSONL frame. If a malformed-message fault is pending, writes a
/// truncated line instead and clears the fault.
async fn write_frame(shared: &Shared, write: &mut OwnedWriteHalf, frame: &Value) -> std::io::Result<()> {
    let malformed = std::mem::take(&mut lock(&shared.control).malformed_next);
    let mut line = if malformed {
        String::from("{\"type\":\"session_event\",\"activeSessionId\":")
    } else {
        frame.to_string()
    };
    line.push('\n');
    write.write_all(line.as_bytes()).await?;
    write.flush().await
}
