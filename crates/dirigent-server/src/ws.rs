//! The event WebSocket: hello, optional resume, replay or resync, live events in order, ping and lag handling.
//!
//! The live receiver is created before `hello`, so events published while the client decides whether to resume
//! stay queued for it. Events the replay already sent are skipped by sequence number, never delivered twice.

use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use dirigent_protocol::PROTOCOL_VERSION;
use dirigent_protocol::ws::{ClientMessage, ServerMessage};
use dirigent_types::SessionEvent;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::app::AppState;

/// How long the server waits for an optional `resume` after `hello`.
pub const RESUME_WAIT: Duration = Duration::from_secs(2);

/// `GET /api/v1/events`: upgrades to the event WebSocket. The cookie and Origin checks ran in the guard.
pub async fn upgrade(State(state): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| run(state, socket))
}

/// Serialises one server message and sends it as a text frame. Returns `false` if the socket is gone.
async fn send_msg(socket: &mut WebSocket, msg: &ServerMessage) -> bool {
    match serde_json::to_string(msg) {
        Ok(json) => socket.send(Message::Text(json.into())).await.is_ok(),
        Err(_) => false,
    }
}

/// Waits up to [`RESUME_WAIT`] for a `resume` message. `Ok(None)` if none arrived in time.
/// `Err(())` if the client closed the socket.
async fn wait_for_resume(socket: &mut WebSocket) -> Result<Option<u64>, ()> {
    let wait = async {
        loop {
            match socket.recv().await {
                Some(Ok(Message::Text(body))) => {
                    if let Ok(ClientMessage::Resume { since }) = serde_json::from_str(body.as_str()) {
                        return Ok(Some(since));
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(()),
                Some(Ok(_)) => {}
            }
        }
    };
    match tokio::time::timeout(RESUME_WAIT, wait).await {
        Ok(result) => result,
        Err(_) => Ok(None),
    }
}

/// Runs one connection to completion: subscribe, hello, optional resume, then the live loop.
async fn run(state: AppState, mut socket: WebSocket) {
    // Subscribe before `hello`: nothing published from here on can be missed.
    let subscription = state.hub.subscribe(None);
    let hello =
        ServerMessage::Hello { protocol_version: PROTOCOL_VERSION, server_seq: subscription.server_seq };
    if !send_msg(&mut socket, &hello).await {
        return;
    }
    let Ok(since) = wait_for_resume(&mut socket).await else {
        return;
    };
    let mut last_sent = subscription.server_seq;
    if let Some(since) = since {
        if let Some(events) = state.hub.replay_since(since) {
            for (seq, event) in events {
                if !send_event(&mut socket, seq, event).await {
                    return;
                }
                last_sent = last_sent.max(seq);
            }
        } else {
            let current = state.hub.server_seq();
            if !send_msg(&mut socket, &ServerMessage::Resync { server_seq: current }).await {
                return;
            }
            last_sent = last_sent.max(current);
        }
    }
    stream_live(&mut socket, subscription.live, last_sent).await;
}

/// Sends one event frame.
async fn send_event(socket: &mut WebSocket, seq: u64, event: SessionEvent) -> bool {
    send_msg(socket, &ServerMessage::Event { seq, event }).await
}

/// Streams live events in order, answers pings, and sends `resync` if this receiver lagged behind the broadcast.
/// Events at or below `last_sent` were already delivered and are skipped.
async fn stream_live(
    socket: &mut WebSocket,
    mut live: broadcast::Receiver<crate::hub::Stamped>,
    mut last_sent: u64,
) {
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(body))) => {
                    if let Ok(ClientMessage::Ping) = serde_json::from_str(body.as_str())
                        && !send_msg(socket, &ServerMessage::Pong).await
                    {
                        return;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            received = live.recv() => match received {
                Ok((seq, event)) => {
                    if seq <= last_sent {
                        continue;
                    }
                    if !send_event(socket, seq, event).await {
                        return;
                    }
                    last_sent = seq;
                }
                Err(RecvError::Lagged(_)) => {
                    let _ = send_msg(socket, &ServerMessage::Resync { server_seq: last_sent }).await;
                    return;
                }
                Err(RecvError::Closed) => return,
            },
        }
    }
}
