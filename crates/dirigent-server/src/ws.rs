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
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;

use crate::app::AppState;
use crate::auth::constant_time_eq;
use crate::browser::stream::{self as browser_stream, FrameSubs};
use crate::hub::Envelope;
use axum::Extension;
use dirigent_store::AuthSession;

/// How long the server waits for an optional `resume` after `hello`.
pub const RESUME_WAIT: Duration = Duration::from_secs(2);

/// `GET /api/v1/events`: upgrades to the event WebSocket. The cookie and Origin checks ran in the guard.
pub async fn upgrade(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| run(state, auth.token_hash, socket))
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
async fn run(state: AppState, owner: String, mut socket: WebSocket) {
    // Subscribe before `hello`: nothing published from here on can be missed. The guard counts this stream for its
    // session; when the last stream of a session closes, its content searches are cancelled.
    let _stream = state.search.streams.open_socket(&owner);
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
                if !send_envelope(&mut socket, seq, event, &owner).await {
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
    let mut frames = FrameSubs::new();
    stream_live(
        &mut socket,
        &state,
        subscription.live,
        subscription.server_seq,
        last_sent,
        &owner,
        &mut frames,
    )
    .await;
}

/// Answers a `resume` that arrives after the initial window, on a connection that is already streaming.
///
/// Events published before this connection subscribed were never sent on it, and events after that point were
/// already streamed in order. A `since` older than `base` (the subscription point) therefore cannot be replayed
/// in order and gets `resync`. Otherwise the buffered events after `since` are sent, skipping those already sent.
/// Returns `false` if the socket broke.
async fn answer_late_resume(
    socket: &mut WebSocket,
    state: &AppState,
    since: u64,
    base: u64,
    last_sent: &mut u64,
    owner: &str,
) -> bool {
    let replay = if since < base { None } else { state.hub.replay_since(since) };
    let Some(events) = replay else {
        let current = state.hub.server_seq();
        if !send_msg(socket, &ServerMessage::Resync { server_seq: current }).await {
            return false;
        }
        *last_sent = (*last_sent).max(current);
        return true;
    };
    for (seq, event) in events {
        if seq <= *last_sent {
            continue;
        }
        if !send_envelope(socket, seq, event, owner).await {
            return false;
        }
        *last_sent = seq;
    }
    true
}

/// Sends one sequenced frame: a session event as `Event`, a global event as `Global`. A scoped event goes out only to
/// its owner; for other connections nothing is sent and the call still reports the socket as alive.
async fn send_envelope(socket: &mut WebSocket, seq: u64, event: Envelope, owner: &str) -> bool {
    let msg = match event {
        Envelope::Session(event) => ServerMessage::Event { seq, event },
        Envelope::Global(event) => ServerMessage::Global { seq, event },
        Envelope::Scoped { owner: target, event } => {
            if !constant_time_eq(&target, owner) {
                return true;
            }
            ServerMessage::Global { seq, event }
        }
    };
    send_msg(socket, &msg).await
}

/// Streams live events in order, answers pings, and sends `resync` if this receiver lagged behind the broadcast.
/// Events at or below `last_sent` were already delivered and are skipped.
async fn stream_live(
    socket: &mut WebSocket,
    state: &AppState,
    mut live: broadcast::Receiver<crate::hub::Stamped>,
    base: u64,
    mut last_sent: u64,
    owner: &str,
    frames: &mut FrameSubs,
) {
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(body))) => {
                    // Browser subscriptions are answered here; any other text is an event-stream message.
                    if let Some(alive) =
                        browser_stream::handle_message(socket, state, owner, frames, body.as_str()).await
                    {
                        if !alive {
                            return;
                        }
                        continue;
                    }
                    match serde_json::from_str::<ClientMessage>(body.as_str()) {
                        Ok(ClientMessage::Ping) => {
                            if !send_msg(socket, &ServerMessage::Pong).await {
                                return;
                            }
                        }
                        Ok(ClientMessage::Resume { since }) => {
                            if !answer_late_resume(socket, state, since, base, &mut last_sent, owner).await {
                                return;
                            }
                        }
                        Err(_) => {}
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            frame = frames.next() => match frame {
                Some(frame) => {
                    if !browser_stream::send_frame(socket, &frame).await {
                        return;
                    }
                }
                None => return,
            },
            received = live.recv() => match received {
                Ok((seq, event)) => {
                    if seq <= last_sent {
                        continue;
                    }
                    if !send_envelope(socket, seq, event, owner).await {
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
