//! Event latency: added time from the driver's emit to receipt by a WebSocket client on loopback.
//!
//! The first prompt is a warm-up turn whose events are discarded. The measured turn emits `samples` chunks; each
//! chunk's text holds its emit time in microseconds since the driver's epoch.

use std::time::Instant;

use anyhow::{Context, bail};
use dirigent_protocol::routes;
use dirigent_protocol::ws::ServerMessage;
use dirigent_types::{SessionEventKind, SessionInfo};
use futures::StreamExt;
use serde_json::json;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

use crate::harness::{Client, Running};

/// Chunks emitted by the measured turn.
pub const DEFAULT_SAMPLES: usize = 2_000;

/// Seconds the receiver waits for any single message before the run counts as failed.
const RECV_TIMEOUT_SECS: u64 = 10;

/// Latency samples in microseconds, one per chunk, in arrival order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LatencySamples {
    /// Emit-to-receipt time of each chunk of the measured turn.
    pub added_us: Vec<f64>,
}

/// Runs a warm-up turn and then a measured turn of `samples` chunks through `running`.
///
/// # Errors
///
/// Fails if the session cannot be created or driven, the WebSocket stream ends early, or a chunk is malformed.
pub async fn measure(
    running: &Running,
    epoch: Instant,
    samples: usize,
    warmup_chunks: usize,
) -> anyhow::Result<LatencySamples> {
    let client = Client::pair(running.addr).await?;
    let session = create_session(&client).await?;
    let mut ws = open_events(running, &client).await?;

    run_turn(&client, &session, epoch, warmup_chunks, &mut ws).await.context("warm-up turn")?;
    let added_us = run_turn(&client, &session, epoch, samples, &mut ws).await.context("measured turn")?;
    Ok(LatencySamples { added_us })
}

/// Creates a session on the bench agent and returns its info.
async fn create_session(client: &Client) -> anyhow::Result<SessionInfo> {
    let resp = client.post(routes::CREATE_SESSION, &json!({ "agent_id": "bench" })).await?;
    if resp.status() != reqwest::StatusCode::OK {
        bail!("create session answered {}", resp.status());
    }
    resp.json::<SessionInfo>().await.context("create session answered invalid JSON")
}

/// Opens the event WebSocket with the session cookie and reads its `hello`.
async fn open_events(
    running: &Running,
    client: &Client,
) -> anyhow::Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
> {
    let url = format!("ws://{}{}", running.addr, routes::EVENTS);
    let mut request = url.into_client_request().context("bad WebSocket URL")?;
    request.headers_mut().insert("cookie", client.cookie().parse().context("bad cookie header")?);
    let (ws, _) = tokio_tungstenite::connect_async(request).await.context("WebSocket upgrade refused")?;
    Ok(ws)
}

/// Sends one prompt with `chunks` chunks and collects the latency of every chunk until `TurnEnded`.
async fn run_turn<S>(
    client: &Client,
    session: &SessionInfo,
    epoch: Instant,
    chunks: usize,
    ws: &mut S,
) -> anyhow::Result<Vec<f64>>
where
    S: futures::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + futures::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + Unpin,
{
    let body = json!({ "session_id": session.id, "text": chunks.to_string() });
    let (status, _) = client.call(routes::PROMPT, &body).await?;
    if status != 200 {
        bail!("prompt answered {status}");
    }
    let mut latencies = Vec::with_capacity(chunks);
    loop {
        let next = tokio::time::timeout(std::time::Duration::from_secs(RECV_TIMEOUT_SECS), ws.next()).await;
        let frame = next.context("timed out waiting for an event")?;
        let Some(frame) = frame else { bail!("event stream closed before the turn ended") };
        let Message::Text(text) = frame.context("WebSocket error")? else { continue };
        let msg: ServerMessage = serde_json::from_str(&text).context("invalid server message")?;
        let ServerMessage::Event { event, .. } = msg else { continue };
        match event.kind {
            SessionEventKind::AgentMessageChunk { text, .. } => {
                // Receipt is read from the same epoch the driver stamps with, so the difference is the latency.
                let received_us = epoch.elapsed().as_micros();
                let emitted_us: u128 = text.parse().context("chunk carries no emit time")?;
                latencies.push(micros_to_f64(received_us.saturating_sub(emitted_us)));
            }
            SessionEventKind::TurnEnded { .. } => break,
            _ => {}
        }
    }
    Ok(latencies)
}

/// Converts a microsecond count to `f64`; the values stay far below 2^53.
#[allow(clippy::cast_precision_loss, reason = "microsecond values stay far below 2^53")]
fn micros_to_f64(us: u128) -> f64 {
    us as f64
}
