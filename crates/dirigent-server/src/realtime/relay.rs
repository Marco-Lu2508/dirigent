//! The relay loop of one realtime session: browser socket on one side, the provider seam on the other.
//!
//! Rules: the first frame must be `start` (checked against the allow-lists); audio is forwarded unchanged and never
//! stored; tool calls come from a closed set and `start_task` runs only after the user's `confirm`; the idle and
//! maximum limits are read from the injected clock; any protocol violation ends the session with a typed `error`
//! frame. Which side's buffers drop what is documented in [`super::live`].

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_forge::clock::Clock;
use dirigent_types::{RealtimeClientFrame, RealtimeServerFrame, RealtimeSettings};
use dirigent_voice::realtime::{
    Answer, Confirmations, Limits, MAX_AUDIO_FRAME_BYTES, MAX_PENDING_CALLS, ProviderEvent, ProviderRx,
    QUEUE_FRAMES, RealtimeProvider, Tool, ToolError, ToolHost, Wake, check_start, next_wake,
};
use dirigent_voice::remote::ApiKey;
use futures::StreamExt;
use futures::stream::SplitStream;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use super::ActiveSlot;
use super::live::{Live, Outbox, write_loop};

/// Longest wait for the provider to accept the connection. Real time: it bounds a network call, not a session.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest wait for the writer task to flush the last frames.
const WRITER_WAIT: Duration = Duration::from_secs(2);
/// Longest `call_id` accepted from the provider, in bytes.
const CALL_ID_MAX: usize = 128;

/// Everything one relay needs, resolved by the route before the upgrade.
pub(crate) struct Session {
    pub limits: Limits,
    pub settings: RealtimeSettings,
    pub key: ApiKey,
    pub provider: Arc<dyn RealtimeProvider>,
    pub clock: Arc<dyn Clock>,
    pub tools: Arc<dyn ToolHost>,
    /// Held until the relay ends: one relay per browser session.
    pub _slot: ActiveSlot,
}

/// Runs the session to its end and closes both sides.
pub(crate) async fn run(session: Session, socket: WebSocket) {
    let (sink, mut stream) = socket.split();
    let (mut outbox, queue) = Outbox::new(QUEUE_FRAMES);
    let writer = tokio::spawn(write_loop(sink, queue));
    let reason = drive(&session, &mut stream, &mut outbox).await;
    let _ = outbox.frame(&RealtimeServerFrame::Closed { reason: reason.to_owned() });
    tracing::info!(reason, dropped_audio = outbox.dropped, "realtime session closed");
    drop(outbox);
    let _ = tokio::time::timeout(WRITER_WAIT, writer).await;
    drop(session);
}

/// Waits for `start`, connects the provider, then serves. Returns the reason the session ended.
async fn drive(s: &Session, stream: &mut SplitStream<WebSocket>, out: &mut Outbox) -> &'static str {
    let started = s.clock.now();
    let mut last = started;
    let params = loop {
        let Wake::In(wait) = next_wake(s.clock.now(), last, started, s.limits) else {
            return expired(s, started, last);
        };
        tokio::select! {
            () = s.clock.sleep(wait) => {}
            msg = stream.next() => match msg {
                Some(Ok(Message::Text(text))) => {
                    last = s.clock.now();
                    match serde_json::from_str::<RealtimeClientFrame>(text.as_str()) {
                        Ok(RealtimeClientFrame::Start { model, voice }) => {
                            match check_start(&s.settings, &model, &voice) {
                                Ok(params) => break params,
                                Err(refusal) => {
                                    out.error(refusal.code());
                                    return "refused";
                                }
                            }
                        }
                        Ok(RealtimeClientFrame::Stop) => return "stopped",
                        Ok(_) => {
                            out.error("start_required");
                            return "refused";
                        }
                        Err(_) => {
                            out.error("bad_frame");
                            return "refused";
                        }
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Binary(_))) => {
                    out.error("start_required");
                    return "refused";
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return "client_closed",
            }
        }
    };
    let connect = s.provider.connect(&params, &s.key);
    let link = match tokio::time::timeout(CONNECT_TIMEOUT, connect).await {
        Ok(Ok(link)) => link,
        Ok(Err(error)) => {
            tracing::warn!(%error, "realtime provider connection failed");
            out.error("provider_unavailable");
            return "provider_unavailable";
        }
        Err(_) => {
            out.error("provider_unavailable");
            return "provider_unavailable";
        }
    };
    tracing::info!(model = %params.model, "realtime session started");
    let (live, rx) = Live::start(link);
    let reason = if out.frame(&RealtimeServerFrame::Ready) {
        let mut relay = Relay::new(s, out, &live, started, last);
        relay.serve(stream, rx).await
    } else {
        "backpressure"
    };
    live.finish().await;
    reason
}

/// The end reason of a session whose limit is reached.
fn expired(s: &Session, started: Duration, last: Duration) -> &'static str {
    match next_wake(s.clock.now(), last, started, s.limits) {
        Wake::Expired(reason) => reason.code(),
        Wake::In(_) => "idle_timeout",
    }
}

/// The state of a running session.
struct Relay<'a> {
    s: &'a Session,
    out: &'a mut Outbox,
    live: &'a Live,
    gate: Confirmations,
    running: JoinSet<(String, Result<Value, ToolError>)>,
    started: Duration,
    last: Duration,
}

impl<'a> Relay<'a> {
    fn new(s: &'a Session, out: &'a mut Outbox, live: &'a Live, started: Duration, last: Duration) -> Self {
        Self { s, out, live, gate: Confirmations::new(), running: JoinSet::new(), started, last }
    }

    /// The loop. Returns why the session ended.
    async fn serve(
        &mut self,
        stream: &mut SplitStream<WebSocket>,
        mut rx: Box<dyn ProviderRx>,
    ) -> &'static str {
        loop {
            let Wake::In(wait) = next_wake(self.s.clock.now(), self.last, self.started, self.s.limits) else {
                return expired(self.s, self.started, self.last);
            };
            let ended = tokio::select! {
                () = self.s.clock.sleep(wait) => None,
                msg = stream.next() => self.client(msg),
                event = rx.next() => self.provider(event),
                Some(done) = self.running.join_next(), if !self.running.is_empty() => self.finished(done),
            };
            if let Some(reason) = ended {
                return reason;
            }
        }
    }

    /// One message of the browser.
    fn client(&mut self, msg: Option<Result<Message, axum::Error>>) -> Option<&'static str> {
        match msg {
            Some(Ok(Message::Text(text))) => {
                self.last = self.s.clock.now();
                let Ok(frame) = serde_json::from_str::<RealtimeClientFrame>(text.as_str()) else {
                    return Some(self.refuse("bad_frame"));
                };
                match frame {
                    RealtimeClientFrame::Audio { pcm16_b64 } => match STANDARD.decode(pcm16_b64) {
                        Ok(pcm) => self.audio(pcm),
                        Err(_) => Some(self.refuse("bad_audio")),
                    },
                    RealtimeClientFrame::Confirm { call_id, ok } => self.confirm(&call_id, ok),
                    RealtimeClientFrame::Start { .. } => {
                        self.out.error("already_started");
                        None
                    }
                    RealtimeClientFrame::Stop => Some("stopped"),
                }
            }
            Some(Ok(Message::Binary(bytes))) => {
                self.last = self.s.clock.now();
                self.audio(bytes.to_vec())
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => None,
            Some(Ok(Message::Close(_)) | Err(_)) | None => Some("client_closed"),
        }
    }

    /// Sends an error frame and ends the session.
    fn refuse(&mut self, code: &'static str) -> &'static str {
        self.out.error(code);
        "refused"
    }

    /// Forwards microphone audio; a full queue drops the frame (see `live`).
    fn audio(&mut self, pcm: Vec<u8>) -> Option<&'static str> {
        if pcm.len() > MAX_AUDIO_FRAME_BYTES {
            return Some(self.refuse("frame_too_large"));
        }
        if !pcm.len().is_multiple_of(2) {
            return Some(self.refuse("bad_audio"));
        }
        if !pcm.is_empty() && !self.live.audio(pcm) {
            self.out.dropped += 1;
        }
        None
    }

    /// The user's answer to a pending call.
    fn confirm(&mut self, call_id: &str, ok: bool) -> Option<&'static str> {
        match self.gate.answer(call_id, ok) {
            Answer::Run(tool) => self.spawn(call_id, tool),
            Answer::Refused => self.reply(call_id, json!({ "error": "refused" })),
            Answer::Unknown => {
                self.out.error("unknown_call");
                None
            }
        }
    }

    /// Delivers a result to the provider; a full result queue ends the session.
    fn reply(&mut self, call_id: &str, output: Value) -> Option<&'static str> {
        if self.live.result(call_id, output) { None } else { Some("backpressure") }
    }

    /// Starts a tool in the background so the loop keeps reading.
    fn spawn(&mut self, call_id: &str, tool: Tool) -> Option<&'static str> {
        if self.running.len() >= MAX_PENDING_CALLS {
            self.out.error("too_many_calls");
            return self.reply(call_id, json!({ "error": "too_many_calls" }));
        }
        let host = Arc::clone(&self.s.tools);
        let id = call_id.to_owned();
        self.running.spawn(async move {
            let outcome = host.execute(&tool).await;
            (id, outcome)
        });
        None
    }

    /// A tool ended: its output goes to the provider.
    fn finished(
        &mut self,
        done: Result<(String, Result<Value, ToolError>), tokio::task::JoinError>,
    ) -> Option<&'static str> {
        let (id, outcome) = done.ok()?;
        match outcome {
            Ok(value) => self.reply(&id, value),
            Err(error) => self.reply(&id, json!({ "error": error.code() })),
        }
    }

    /// One event of the provider.
    fn provider(&mut self, event: Option<ProviderEvent>) -> Option<&'static str> {
        match event {
            Some(ProviderEvent::Audio(pcm)) => {
                self.out.audio(&pcm);
                None
            }
            Some(ProviderEvent::Transcript { role, text }) => {
                let frame = RealtimeServerFrame::Transcript { role, text };
                if self.out.frame(&frame) { None } else { Some("backpressure") }
            }
            Some(ProviderEvent::ToolCall { call_id, name, args }) => self.tool_call(&call_id, &name, &args),
            Some(ProviderEvent::Closed) | None => Some("provider_closed"),
        }
    }

    /// A tool call of the model: unknown names and bad arguments are refused, `start_task` waits for the user.
    fn tool_call(&mut self, call_id: &str, name: &str, args: &Value) -> Option<&'static str> {
        let parsed = if call_id.is_empty() || call_id.len() > CALL_ID_MAX {
            Err(ToolError::BadArgs)
        } else {
            Tool::parse(name, args)
        };
        let tool = match parsed {
            Ok(tool) => tool,
            Err(error) => {
                self.out.error(error.code());
                let id: String = call_id.chars().take(CALL_ID_MAX).collect();
                return self.reply(&id, json!({ "error": error.code() }));
            }
        };
        if !tool.needs_confirm() {
            return self.spawn(call_id, tool);
        }
        let ask = RealtimeServerFrame::ToolCall {
            call_id: call_id.to_owned(),
            name: tool.name().to_owned(),
            args: args.clone(),
        };
        if !self.gate.submit(call_id, tool) {
            self.out.error("too_many_calls");
            return self.reply(call_id, json!({ "error": "too_many_calls" }));
        }
        if self.out.frame(&ask) { None } else { Some("backpressure") }
    }
}
