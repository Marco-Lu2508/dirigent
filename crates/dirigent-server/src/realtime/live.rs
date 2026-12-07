//! Buffers of the relay. Both directions are bounded queues.
//!
//! Drop policy: audio is perishable, so a full audio queue drops the NEWEST frame and counts it (browser to provider
//! in [`Live::audio`], provider to browser in [`Outbox::audio`]). Control frames (`ready`, `closed`, `error`,
//! transcripts, tool calls and results) are never dropped: if one cannot be queued the session ends with
//! `backpressure` instead. Tool results have their own small queue, so audio can never push them out.

use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, close_code};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_types::RealtimeServerFrame;
use dirigent_voice::realtime::{MAX_PENDING_CALLS, ProviderLink, ProviderRx, ProviderTx, QUEUE_FRAMES};
use futures::SinkExt;
use futures::stream::SplitSink;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Longest wait for the provider pump to finish after the queues closed.
const PUMP_WAIT: Duration = Duration::from_secs(2);

/// The bounded queue to the browser's socket.
pub(crate) struct Outbox {
    tx: mpsc::Sender<Message>,
    /// Audio frames dropped because the queue was full.
    pub dropped: u64,
}

impl Outbox {
    /// A queue of `capacity` frames and the receiver the writer drains.
    pub(crate) fn new(capacity: usize) -> (Self, mpsc::Receiver<Message>) {
        let (tx, rx) = mpsc::channel(capacity);
        (Self { tx, dropped: 0 }, rx)
    }

    /// Queues a control frame. `false` when the queue is full or closed: the caller ends the session.
    pub(crate) fn frame(&self, frame: &RealtimeServerFrame) -> bool {
        match serde_json::to_string(frame) {
            Ok(json) => self.tx.try_send(Message::Text(json.into())).is_ok(),
            Err(_) => false,
        }
    }

    /// Queues an error frame with a stable code.
    pub(crate) fn error(&self, code: &str) -> bool {
        self.frame(&RealtimeServerFrame::Error { code: code.to_owned() })
    }

    /// Queues assistant audio; a full queue drops this frame and counts it.
    pub(crate) fn audio(&mut self, pcm: &[u8]) {
        let frame = RealtimeServerFrame::Audio { pcm16_b64: STANDARD.encode(pcm) };
        let Ok(json) = serde_json::to_string(&frame) else { return };
        if self.tx.try_send(Message::Text(json.into())).is_err() {
            self.dropped += 1;
        }
    }
}

/// Writes the queue to the socket. When the queue closes it sends a normal close frame.
pub(crate) async fn write_loop(mut sink: SplitSink<WebSocket, Message>, mut rx: mpsc::Receiver<Message>) {
    while let Some(message) = rx.recv().await {
        if sink.send(message).await.is_err() {
            return;
        }
    }
    let close = CloseFrame { code: close_code::NORMAL, reason: "".into() };
    let _ = sink.send(Message::Close(Some(close))).await;
    let _ = sink.close().await;
}

/// The open provider connection: the receiving half, the bounded queues to the sending half and its pump task.
pub(crate) struct Live {
    audio: mpsc::Sender<Vec<u8>>,
    results: mpsc::Sender<(String, Value)>,
    pump: JoinHandle<()>,
}

impl Live {
    /// Starts the pump of `link`; returns the live handle and the receiving half, which the relay loop polls itself.
    pub(crate) fn start(link: ProviderLink) -> (Self, Box<dyn ProviderRx>) {
        let (audio, audio_rx) = mpsc::channel(QUEUE_FRAMES);
        let (results, results_rx) = mpsc::channel(MAX_PENDING_CALLS + 1);
        let pump = tokio::spawn(pump(link.tx, audio_rx, results_rx));
        (Self { audio, results, pump }, link.rx)
    }

    /// Queues microphone audio for the provider; `false` when the queue was full and the frame was dropped.
    pub(crate) fn audio(&self, pcm: Vec<u8>) -> bool {
        self.audio.try_send(pcm).is_ok()
    }

    /// Queues a tool result. The queue holds more than the calls that can be in flight at once.
    pub(crate) fn result(&self, call_id: &str, output: Value) -> bool {
        self.results.try_send((call_id.to_owned(), output)).is_ok()
    }

    /// Closes the queues and waits for the pump, which closes the provider connection.
    pub(crate) async fn finish(self) {
        drop(self.audio);
        drop(self.results);
        let _ = tokio::time::timeout(PUMP_WAIT, self.pump).await;
    }
}

/// Delivers the queued frames to the provider, tool results first, and closes the connection when the queues close.
async fn pump(
    mut tx: Box<dyn ProviderTx>,
    mut audio: mpsc::Receiver<Vec<u8>>,
    mut results: mpsc::Receiver<(String, Value)>,
) {
    loop {
        tokio::select! {
            biased;
            result = results.recv() => match result {
                Some((id, output)) => {
                    if tx.send_tool_result(&id, output).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
            frame = audio.recv() => match frame {
                Some(pcm) => {
                    if tx.send_audio(pcm).await.is_err() {
                        break;
                    }
                }
                None => break,
            },
        }
    }
    tx.close().await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]
    use super::*;

    #[tokio::test]
    async fn a_full_queue_drops_new_audio_and_refuses_control_frames() {
        let (mut outbox, mut rx) = Outbox::new(2);
        outbox.audio(&[1]);
        outbox.audio(&[2]);
        outbox.audio(&[3]);
        assert_eq!(outbox.dropped, 1, "the third audio frame is dropped, not queued");
        assert!(!outbox.error("x"), "a control frame cannot be queued into a full queue");
        assert!(rx.recv().await.is_some());
        assert!(outbox.error("x"), "after a frame was read there is room again");
        assert_eq!(outbox.dropped, 1);
    }
}
