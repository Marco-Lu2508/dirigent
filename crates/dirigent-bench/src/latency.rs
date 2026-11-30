//! Event latency: added time from the driver's emit to receipt by a WebSocket client on loopback.
//!
//! Two turns are measured. The budgeted turn is paced at one chunk every [`Sizes::pace_ms`] milliseconds, which is a realistic
//! streaming rate, so the numbers are per-chunk transport latency. The burst turn emits every chunk at once; its
//! throughput is reported as an extra metric and its latency is mostly queueing, so it is not budgeted. Each chunk's
//! text holds its emit time in microseconds since the driver's epoch.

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

/// Sizes of the three turns. The full run uses [`Sizes::FULL`]; the smoke test uses [`Sizes::SMOKE`].
#[derive(Debug, Clone, Copy)]
pub struct Sizes {
    /// Discarded warm-up chunks.
    pub warmup: usize,
    /// Chunks in the paced, budgeted turn.
    pub paced: usize,
    /// Milliseconds between paced chunks: 5 ms is 200 chunks per second.
    pub pace_ms: u64,
    /// Chunks in the burst turn that gives the throughput metric.
    pub burst: usize,
}

impl Sizes {
    /// 100 warm-up chunks, 1,000 paced chunks at 5 ms, 2,000 burst chunks.
    pub const FULL: Self = Self { warmup: 100, paced: 1_000, pace_ms: 5, burst: 2_000 };
    /// A few chunks at 1 ms, for the smoke test only.
    pub const SMOKE: Self = Self { warmup: 5, paced: 50, pace_ms: 1, burst: 200 };
}

/// Seconds the receiver waits for any single message before the run counts as failed.
const RECV_TIMEOUT_SECS: u64 = 10;

/// Latency samples in microseconds, one per chunk, in arrival order, and the burst throughput.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LatencySamples {
    /// Emit-to-receipt time of each chunk of the paced turn (budgeted).
    pub added_us: Vec<f64>,
    /// Chunks per second from the first emit to the last receipt of the burst turn (not budgeted).
    pub burst_per_s: f64,
}

/// Runs a warm-up turn, the paced turn and the burst turn through `running`.
///
/// # Errors
///
/// Fails if the session cannot be created or driven, the WebSocket stream ends early, or a chunk is malformed.
pub async fn measure(running: &Running, epoch: Instant, sizes: Sizes) -> anyhow::Result<LatencySamples> {
    let client = Client::pair(running.addr).await?;
    let session = create_session(&client).await?;
    let mut ws = open_events(running, &client).await?;

    let warm = format!("{}", sizes.warmup);
    run_turn(&client, &session, epoch, &warm, &mut ws).await.context("warm-up turn")?;
    let paced_prompt = format!("{}@{}", sizes.paced, sizes.pace_ms);
    let paced = run_turn(&client, &session, epoch, &paced_prompt, &mut ws).await.context("paced turn")?;
    let burst_prompt = format!("{}", sizes.burst);
    let burst = run_turn(&client, &session, epoch, &burst_prompt, &mut ws).await.context("burst turn")?;
    Ok(LatencySamples { added_us: paced.latencies, burst_per_s: burst.per_second() })
}

/// One turn's receipts: per-chunk latency, and the first emit and last receipt times for throughput.
struct TurnTimes {
    latencies: Vec<f64>,
    first_emit: Option<u128>,
    last_receipt: Option<u128>,
}

impl TurnTimes {
    /// Chunks per second between the first emit and the last receipt; zero when there is nothing to divide.
    fn per_second(&self) -> f64 {
        match (self.first_emit, self.last_receipt) {
            (Some(first), Some(last)) if last > first => {
                #[allow(
                    clippy::cast_precision_loss,
                    reason = "chunk counts and microseconds stay far below 2^53"
                )]
                let rate = self.latencies.len() as f64 / ((last - first) as f64 / 1_000_000.0);
                rate
            }
            _ => 0.0,
        }
    }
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
async fn open_events(running: &Running, client: &Client) -> anyhow::Result<WsStream> {
    let url = format!("ws://{}{}", running.addr, routes::EVENTS);
    let mut request = url.into_client_request().context("bad WebSocket URL")?;
    request.headers_mut().insert("cookie", client.cookie().parse().context("bad cookie header")?);
    let (ws, _) = tokio_tungstenite::connect_async(request).await.context("WebSocket upgrade refused")?;
    Ok(ws)
}

/// Sends one prompt and collects every chunk's latency until `TurnEnded`.
async fn run_turn(
    client: &Client,
    session: &SessionInfo,
    epoch: Instant,
    prompt: &str,
    ws: &mut WsStream,
) -> anyhow::Result<TurnTimes> {
    let body = json!({ "session_id": session.id, "text": prompt });
    let (status, _) = client.call(routes::PROMPT, &body).await?;
    if status != 200 {
        bail!("prompt answered {status}");
    }
    let mut times = TurnTimes { latencies: Vec::new(), first_emit: None, last_receipt: None };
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
                times.first_emit.get_or_insert(emitted_us);
                times.last_receipt = Some(received_us);
                times.latencies.push(micros_to_f64(received_us.saturating_sub(emitted_us)));
            }
            SessionEventKind::TurnEnded { .. } => break,
            _ => {}
        }
    }
    Ok(times)
}

/// The client side of the event WebSocket.
type WsStream = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Converts a microsecond count to `f64`; the values stay far below 2^53.
#[allow(clippy::cast_precision_loss, reason = "microsecond values stay far below 2^53")]
fn micros_to_f64(us: u128) -> f64 {
    us as f64
}
