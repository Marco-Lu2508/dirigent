//! The terminal stream: `GET /api/v1/terminals/{id}/stream`. Frames of one terminal go to one connection.
//!
//! The upgrade runs behind `guard::require_session` (cookie, Origin, not the token in the query), and the terminal
//! lookup runs before the upgrade, so a foreign or unknown id gets a plain 404 and no socket is opened.
//!
//! Protocol: the server sends either a `term_snapshot` (the full screen) or the `term_frame`s after `since`. Later
//! frames follow in order. A `TermAck` from the client moves a per-connection cursor only. A lagged receiver gets a
//! fresh snapshot and carries on. The stream ends when the terminal is closed; it never stops the terminal.

use axum::Extension;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use dirigent_protocol::api::TermAck;
use dirigent_store::AuthSession;
use dirigent_types::{SessionId, TermFrame, TermSnapshot, TerminalEvent, TerminalId};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast::error::RecvError;

use super::map_err;
use crate::app::AppState;
use crate::error::HttpError;

/// Query of the stream: the last sequence number the client has applied.
#[derive(Debug, Deserialize)]
pub(crate) struct StreamQuery {
    /// Sequence number to resume after; absent means a fresh connection.
    since: Option<u64>,
}

/// One message from the server on the stream.
#[derive(Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum TermMessage {
    /// The full visible screen, at `seq`.
    Snapshot(TermSnapshot),
    /// Screen damage since the previous frame.
    Frame(TermFrame),
}

/// Upgrades to the terminal stream of one terminal the caller may read: an owned one or a script terminal.
pub(crate) async fn upgrade(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthSession>,
    Path(raw): Path<String>,
    Query(query): Query<StreamQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, HttpError> {
    let id = TerminalId::new(raw);
    let session = state.terminals.lookup_read(&auth.token_hash, &id).map_err(map_err)?;
    state.terminals.manager().info(&session, &id).map_err(map_err)?;
    Ok(ws.on_upgrade(move |socket| run(state, session, id, query.since, socket)))
}

/// Serialises one message and sends it as a text frame. Returns `false` if the socket is gone.
async fn send(socket: &mut WebSocket, msg: &TermMessage) -> bool {
    match serde_json::to_string(msg) {
        Ok(json) => socket.send(Message::Text(json.into())).await.is_ok(),
        Err(_) => false,
    }
}

/// Runs one connection. The client is attached before the ring is read, so no frame falls between the two; frames
/// the replay already sent are skipped by sequence number.
async fn run(state: AppState, session: SessionId, id: TerminalId, since: Option<u64>, mut socket: WebSocket) {
    let manager = state.terminals.manager().clone();
    let client = state.terminals.next_client();
    let Ok(mut rx) = manager.attach(&session, &id, client) else {
        return;
    };
    let mut last_sent: u64 = 0;
    // Acknowledged sequence of this connection; kept per connection and never applied to the terminal.
    let mut acked: u64 = 0;

    // `None` means the ring no longer holds `since` (or no `since` was given): the snapshot is the start.
    let replayed = since.and_then(|seq| manager.frames_since(&session, &id, seq).ok().flatten());
    if let Some(frames) = replayed {
        for frame in frames {
            last_sent = last_sent.max(frame.seq);
            if !send(&mut socket, &TermMessage::Frame(frame)).await {
                let _ = manager.detach(&session, &id, client);
                return;
            }
        }
    } else {
        // Fresh connection, or `since` was evicted from the ring: the snapshot is the only consistent start.
        let Ok(snapshot) = manager.snapshot(&session, &id).await else {
            let _ = manager.detach(&session, &id, client);
            return;
        };
        last_sent = last_sent.max(snapshot.seq);
        if !send(&mut socket, &TermMessage::Snapshot(snapshot)).await {
            let _ = manager.detach(&session, &id, client);
            return;
        }
    }

    loop {
        tokio::select! {
            event = rx.recv() => match event {
                Ok(TerminalEvent::Frame(fid, frame)) if fid == id => {
                    if frame.seq > last_sent {
                        last_sent = frame.seq;
                        if !send(&mut socket, &TermMessage::Frame(frame)).await {
                            break;
                        }
                    }
                }
                Ok(TerminalEvent::Closed(fid)) if fid == id => break,
                Ok(_) => {}
                Err(RecvError::Lagged(_)) => {
                    // Frames were dropped: start again from a full screen.
                    let Ok(snapshot) = manager.snapshot(&session, &id).await else {
                        break;
                    };
                    last_sent = snapshot.seq;
                    if !send(&mut socket, &TermMessage::Snapshot(snapshot)).await {
                        break;
                    }
                }
                Err(RecvError::Closed) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(body))) => {
                    if let Ok(TermAck { seq }) = serde_json::from_str::<TermAck>(body.as_str()) {
                        acked = acked.max(seq);
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            }
        }
    }
    let _ = manager.detach(&session, &id, client);
}
