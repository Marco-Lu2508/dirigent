//! WebSocket JSON-RPC client for the Hermes gateway (`hermes-gateway-v1`, reference §3.1).
//!
//! A [`GatewayClient`] is one connection. When it ends, every waiting call fails with [`RpcError::Closed`] and the
//! event streams end; reconnecting with a fresh single-use ticket is the job of [`crate::HermesInstance`]. The
//! subprotocol list passed to `connect` contains the ticket: it is never logged and never part of an error. Note that
//! `tungstenite` itself logs the upgrade request at `TRACE` through the `log` facade, so a deployment must keep its
//! `tungstenite` log target below `TRACE`.

mod http_types;
mod rpc;
mod types;

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::error::HermesError;

pub use http_types::{
    CronJob, CronRun, CronRunPage, GraphEdge, GraphNode, LearningGraph, MemoryCard, MemoryNode, SkillContent,
    SkillRow,
};
pub use types::{
    ModelOptions, ModelProvider, ProfileList, ProfileRow, RuntimeDescription, SessionCreateDescriptor,
    SessionListPage, SessionRow, StoredTranscriptPage, StoredTranscriptRow, SubagentList, SubagentRow,
};

/// The subprotocol the gateway must echo.
pub const PROTOCOL: &str = "hermes-gateway-v1";
/// Prefix of the subprotocol that carries the single-use ticket: `hermes-gateway-ticket.<ticket>`.
pub const TICKET_PROTOCOL_PREFIX: &str = "hermes-gateway-ticket.";

/// Pending requests the connection task accepts before `call` waits for room.
const COMMAND_QUEUE: usize = 128;
/// Events a slow subscriber may fall behind before it loses the oldest ones.
const EVENT_QUEUE: usize = 256;

/// Time limits of a gateway connection. The defaults are the ones of the specification.
#[derive(Debug, Clone)]
pub struct GatewayOptions {
    /// How long one call may wait for its answer (default 30 s).
    pub request_timeout: Duration,
    /// Interval of the `gateway.ping` keep-alive (default 20 s). A ping that draws no frame at all ends the connection.
    pub ping_interval: Duration,
    /// How long the TCP connection and the WebSocket upgrade may take (default 10 s).
    pub connect_timeout: Duration,
    /// How long the gateway may take to send `gateway.ready` after the upgrade (default 10 s).
    pub ready_timeout: Duration,
}

impl Default for GatewayOptions {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(30),
            ping_interval: Duration::from_secs(20),
            connect_timeout: Duration::from_secs(10),
            ready_timeout: Duration::from_secs(10),
        }
    }
}

/// How long to wait after failed attempts to reach the gateway: `initial`, doubling, at most `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectPolicy {
    /// Wait after the first failure (default 1 s).
    pub initial: Duration,
    /// Longest wait (default 30 s).
    pub max: Duration,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self { initial: Duration::from_secs(1), max: Duration::from_secs(30) }
    }
}

impl ReconnectPolicy {
    /// The wait after the `failures`-th failure in a row: 1 s, 2 s, 4 s, ... capped at `max`.
    #[must_use]
    pub fn delay(&self, failures: u32) -> Duration {
        let doublings = failures.saturating_sub(1).min(31);
        self.initial.saturating_mul(1_u32 << doublings).min(self.max)
    }
}

/// Why a call did not yield a result.
#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    /// The gateway refused the parameters of `method` (error 4000 or 4001): client and Hermes versions differ.
    #[error("Hermes does not accept `{method}` as sent: Dirigent and Hermes are out of sync")]
    OutOfSync {
        /// The method that was refused.
        method: String,
    },
    /// The gateway answered with an error; `message` is Hermes' own text.
    #[error("Hermes refused the request (code {code}): {message}")]
    Refused {
        /// JSON-RPC error code.
        code: i64,
        /// Message from the gateway.
        message: String,
    },
    /// No answer arrived within the request timeout.
    #[error("the gateway did not answer in time")]
    Timeout,
    /// The connection ended before an answer arrived, or was already closed.
    #[error("the gateway connection is closed")]
    Closed,
    /// The parameters could not be encoded or the result did not have the expected shape.
    #[error("the gateway message has an unexpected shape: {0}")]
    Decode(String),
}

/// An `event` notification of the gateway (`params` of `{"method": "event"}`).
#[derive(Debug, Clone, PartialEq)]
pub struct GatewayEvent {
    /// Event type, for example `subagent.start` or `gateway.ready`.
    pub kind: String,
    /// Session the event belongs to, when it is session-scoped.
    pub session_id: Option<String>,
    /// Per-session sequence number, for replay.
    pub seq: Option<u64>,
    /// Identifies the gateway run the sequence belongs to; a change means the gateway restarted.
    pub replay_epoch: Option<String>,
    /// Admission the event belongs to, when it belongs to a prompt.
    pub admission_id: Option<String>,
    /// Event payload, untyped like the gateway's own contract.
    pub payload: Value,
}

/// One live connection to the gateway. Dropping the last handle closes the socket.
#[derive(Debug)]
pub struct GatewayClient {
    commands: mpsc::Sender<rpc::Command>,
    // Weak: the connection task owns the only sending end, so event streams end when the connection does.
    events: broadcast::WeakSender<GatewayEvent>,
    next_id: AtomicU64,
    request_timeout: Duration,
    ready: GatewayEvent,
}

impl GatewayClient {
    /// Opens a connection with the default time limits. `protocols` must hold [`PROTOCOL`] and the ticket
    /// subprotocol; the gateway must echo [`PROTOCOL`] and send `gateway.ready`.
    pub async fn connect(url: &str, protocols: &[String]) -> Result<Self, HermesError> {
        Self::connect_with(url, protocols, GatewayOptions::default()).await
    }

    /// Like [`connect`](Self::connect) with explicit time limits.
    pub async fn connect_with(
        url: &str,
        protocols: &[String],
        options: GatewayOptions,
    ) -> Result<Self, HermesError> {
        let request = rpc::build_request(url, protocols)?;
        let opened = tokio::time::timeout(
            options.connect_timeout,
            tokio_tungstenite::connect_async_with_config(request, Some(rpc::ws_config()), true),
        )
        .await
        .map_err(|_| HermesError::Io(std::io::ErrorKind::TimedOut.into()))?;
        let (mut socket, response) = opened.map_err(rpc::handshake_error)?;
        rpc::verify_subprotocol(&response)?;
        let ready = tokio::time::timeout(options.ready_timeout, rpc::wait_for_ready(&mut socket))
            .await
            .map_err(|_| HermesError::Protocol("the gateway sent no gateway.ready event in time".into()))??;
        let (commands, inbox) = mpsc::channel(COMMAND_QUEUE);
        let (events, _) = broadcast::channel(EVENT_QUEUE);
        let weak = events.downgrade();
        tokio::spawn(rpc::Actor::new(socket, inbox, events, options.ping_interval).run());
        tracing::debug!("gateway connection ready");
        Ok(Self {
            commands,
            events: weak,
            next_id: AtomicU64::new(1),
            request_timeout: options.request_timeout,
            ready,
        })
    }

    /// Calls `method` and decodes its result. Concurrent calls are matched to their answers by request id.
    ///
    /// `params` should serialise to a JSON object (`()` and `null` are sent as `{}`). The call is bounded by the
    /// request timeout: the wait for an answer is dropped on timeout, but the gateway may still run the request.
    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: P,
    ) -> Result<R, RpcError> {
        let params = match serde_json::to_value(params) {
            Ok(Value::Null) => Value::Object(serde_json::Map::new()),
            Ok(value) => value,
            Err(error) => return Err(RpcError::Decode(format!("could not encode the parameters: {error}"))),
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let frame = rpc::request_frame(id, method, &params);
        let (reply, answer) = oneshot::channel();
        let exchange = async {
            self.commands
                .send(rpc::Command::Request { id, frame, reply })
                .await
                .map_err(|_| RpcError::Closed)?;
            answer.await.map_err(|_| RpcError::Closed)
        };
        let outcome =
            tokio::time::timeout(self.request_timeout, exchange).await.map_err(|_| RpcError::Timeout)??;
        #[cfg(feature = "test-seams")]
        crate::exchange_tap::note(
            "rpc",
            method,
            &params,
            &match &outcome {
                Ok(result) => result.clone(),
                Err(failure) => {
                    serde_json::json!({ "error": { "code": failure.code, "message": failure.message } })
                }
            },
        );
        match outcome {
            Ok(result) => serde_json::from_value(result).map_err(|error| RpcError::Decode(error.to_string())),
            Err(failure) if matches!(failure.code, 4000 | 4001) => {
                Err(RpcError::OutOfSync { method: method.to_owned() })
            }
            Err(failure) => Err(RpcError::Refused { code: failure.code, message: failure.message }),
        }
    }

    /// A stream of the gateway's `event` notifications from now on. A receiver that falls more than 256 events
    /// behind skips the oldest ones (`RecvError::Lagged`); when the connection ends the stream ends (`Closed`), and
    /// the subscriber must reconnect through the instance and subscribe again.
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<GatewayEvent> {
        self.events.upgrade().map_or_else(|| broadcast::channel(1).1, |sender| sender.subscribe())
    }

    /// The `gateway.ready` event of this connection; its `replay_epoch` tells a restarted gateway apart.
    #[must_use]
    pub fn ready_event(&self) -> &GatewayEvent {
        &self.ready
    }

    /// True once the connection has ended; calls then fail with [`RpcError::Closed`].
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.commands.is_closed()
    }
}
