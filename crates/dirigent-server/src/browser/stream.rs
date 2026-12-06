//! Frame stream of the browser service (P4 PB7): per-connection subscriptions to the screencast frames of a tab.
//!
//! A frame reaches a connection only when that connection's paired session owns the tab and subscribed to it. Each
//! subscription has one forwarder task that reads the tab's `broadcast` receiver (drop-oldest per subscriber) and hands
//! frames to the connection's socket loop. Frames are not sequenced through the event hub: a frame is a live image,
//! so the hub's replay ring would only hold stale pictures. No HTTP route serves frames.

use std::collections::HashMap;

use axum::extract::ws::{Message, WebSocket};
use dirigent_browser::BrowserError;
use dirigent_types::{BrowserAction, BrowserFrame, SessionId, TabId};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::app::AppState;

/// Frames queued for one connection before its forwarders wait. The broadcast in front of each forwarder still drops
/// the oldest frames, so a slow connection only costs its own frames.
const CONNECTION_QUEUE: usize = 8;

/// The frame subscriptions of one WebSocket connection.
pub struct FrameSubs {
    tx: mpsc::Sender<BrowserFrame>,
    rx: mpsc::Receiver<BrowserFrame>,
    forwarders: HashMap<TabId, JoinHandle<()>>,
}

impl FrameSubs {
    /// No subscriptions yet.
    #[must_use]
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel(CONNECTION_QUEUE);
        Self { tx, rx, forwarders: HashMap::new() }
    }

    /// Waits for the next frame of any subscribed tab. Cancel-safe: `None` only once every forwarder is gone and the
    /// queue is empty.
    pub async fn next(&mut self) -> Option<BrowserFrame> {
        self.rx.recv().await
    }

    /// Stops the forwarder of `tab`, if any.
    pub fn unsubscribe(&mut self, tab: &TabId) {
        if let Some(task) = self.forwarders.remove(tab) {
            task.abort();
        }
    }

    /// Subscribes the connection to `tab` for `owner`. Only the session that owns the tab gets its frames.
    ///
    /// # Errors
    ///
    /// [`BrowserError::UnknownTab`] when the browser service is missing, the tab does not exist or belongs to another
    /// session; CDP errors from the start of the screencast.
    pub async fn subscribe(
        &mut self,
        state: &AppState,
        owner: &str,
        tab: &TabId,
    ) -> Result<(), BrowserError> {
        let Some(browser) = state.browser.clone() else {
            return Err(BrowserError::UnknownTab(tab.clone()));
        };
        let session = session_of(owner);
        let mut frames = browser.subscribe_frames(&session, tab).await?;
        if let Some(old) = self.forwarders.remove(tab) {
            old.abort();
        }
        let tx = self.tx.clone();
        let task = tokio::spawn(async move {
            loop {
                match frames.recv().await {
                    Ok(frame) => {
                        if tx.send(frame).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        self.forwarders.insert(tab.clone(), task);
        Ok(())
    }
}

impl Default for FrameSubs {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FrameSubs {
    fn drop(&mut self) {
        for task in self.forwarders.values() {
            task.abort();
        }
    }
}

/// The browser session of a paired client: the same key the browser routes use (`browser:` plus the token hash).
#[must_use]
pub fn session_of(owner: &str) -> SessionId {
    SessionId::new(format!("browser:{owner}"))
}

/// Handles `browser.subscribe`, `browser.unsubscribe` and `browser.input` text messages. Returns `None` for any other
/// message, so the caller parses it as an event-stream message; otherwise `Some(alive)`, `false` when the socket is gone.
pub async fn handle_message(
    socket: &mut WebSocket,
    state: &AppState,
    owner: &str,
    subs: &mut FrameSubs,
    text: &str,
) -> Option<bool> {
    let value: Value = serde_json::from_str(text).ok()?;
    let kind = value.get("type")?.as_str()?;
    if kind == "browser.input" {
        return Some(handle_input(socket, state, owner, &value).await);
    }
    if kind != "browser.subscribe" && kind != "browser.unsubscribe" {
        return None;
    }
    let Some(tab) = value.get("tab").and_then(Value::as_str) else {
        return Some(send(socket, &error_frame("invalid", "tab is missing")).await);
    };
    let tab = TabId(tab.to_owned());
    if kind == "browser.unsubscribe" {
        subs.unsubscribe(&tab);
        return Some(true);
    }
    match subs.subscribe(state, owner, &tab).await {
        Ok(()) => Some(true),
        Err(_) => Some(send(socket, &error_frame("forbidden", "no frames for this tab")).await),
    }
}

/// Handles `browser.input` of the owner: `{type, tab, action}`, forwarded only while the browser is taken over.
/// Returns `false` if the socket is gone.
async fn handle_input(socket: &mut WebSocket, state: &AppState, owner: &str, value: &Value) -> bool {
    let Some(tab) = value.get("tab").and_then(Value::as_str) else {
        return send(socket, &error_frame("invalid", "tab is missing")).await;
    };
    let Some(action) =
        value.get("action").cloned().and_then(|v| serde_json::from_value::<BrowserAction>(v).ok())
    else {
        return send(socket, &error_frame("invalid", "action is not valid")).await;
    };
    let Some(browser) = state.browser.clone() else {
        return send(socket, &error_frame("unavailable", "browser is not available")).await;
    };
    match browser.input(&session_of(owner), &TabId(tab.to_owned()), action).await {
        Ok(_) => true,
        Err(BrowserError::Invalid(text)) => send(socket, &error_frame("invalid", &text)).await,
        Err(BrowserError::NotTakenOver | BrowserError::UnknownTab(_)) => {
            send(socket, &error_frame("forbidden", "input is not allowed for this tab")).await
        }
        Err(_) => send(socket, &error_frame("browser_error", "browser error")).await,
    }
}

/// Sends one screencast frame as a `browser_frame` message. Returns `false` if the socket is gone.
pub async fn send_frame(socket: &mut WebSocket, frame: &BrowserFrame) -> bool {
    send(socket, &json!({"type": "browser_frame", "frame": frame})).await
}

/// The error message of a failed browser subscription.
fn error_frame(code: &str, message: &str) -> Value {
    json!({"type": "browser_error", "code": code, "message": message})
}

async fn send(socket: &mut WebSocket, value: &Value) -> bool {
    socket.send(Message::Text(value.to_string().into())).await.is_ok()
}
