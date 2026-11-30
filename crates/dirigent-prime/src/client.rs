//! The daemon client: one connection actor per endpoint, shared by every session through cheap handles.
//!
//! The actor owns the socket. It correlates responses with requests by envelope id, fans session frames out to
//! per-session channels, broadcasts daemon-wide frames, and reconnects with backoff after a loss. Requests that were
//! sent are never retried, so a prompt cannot run twice.

mod actor;
mod frames;
mod handshake;
mod lines;
mod route;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::endpoint::Endpoint;
use crate::wire::{Command, ErrorInfo, Hello, envelope};

pub use frames::{AgentFrame, SessionFrame};

use actor::{Actor, Msg, RequestKind};
use route::Registry;

/// Largest line the client accepts from the daemon.
pub const MAX_LINE_BYTES: usize = 32 * 1024 * 1024;
/// Frames buffered per session before `Lagged`.
pub const SESSION_CHANNEL_CAPACITY: usize = 1024;
/// Requests allowed in flight before `Busy`.
pub const MAX_IN_FLIGHT: usize = 4096;

/// Why a client operation failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ClientError {
    /// The daemon binary does not exist and the daemon had to be started.
    #[error("Prime daemon binary not found: {0}")]
    NotInstalled(std::path::PathBuf),
    /// Nothing usable answers on the socket.
    #[error("Prime daemon unreachable: {0}")]
    Unreachable(String),
    /// The daemon speaks another protocol than Dirigent.
    #[error("Prime daemon is incompatible: {0}")]
    Incompatible(String),
    /// The socket belongs to another user.
    #[error("Prime daemon socket belongs to uid {found}, expected {expected}")]
    PeerUid {
        /// The uid this process runs as.
        expected: u32,
        /// The uid of the daemon process.
        found: u32,
    },
    /// The daemon answered with `success: false`.
    #[error("Prime daemon refused the command: {error}")]
    Rejected {
        /// The daemon's error text.
        error: String,
        /// The typed refusal, when the daemon sent one.
        info: Option<ErrorInfo>,
    },
    /// No answer arrived in time. The command may still have run; it is not retried.
    #[error("Prime daemon did not answer in time")]
    Timeout,
    /// The connection ended before the answer arrived. The command may or may not have run.
    #[error("connection to the Prime daemon was lost")]
    ConnectionLost,
    /// Too many requests are in flight.
    #[error("too many requests in flight to the Prime daemon")]
    Busy,
}

/// State of the connection, for session actors that must re-attach after a loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnState {
    /// The first connection is being set up.
    Connecting,
    /// Connected. `generation` starts at 1 and grows with every reconnect.
    Connected {
        /// Connection generation.
        generation: u64,
    },
    /// The connection is gone and the actor is reconnecting.
    Lost {
        /// When the loss was noticed.
        since: Instant,
    },
}

/// Which peer uid is accepted. The override exists so tests can provoke a mismatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PeerCheck {
    /// The daemon must run as this process's effective uid.
    #[default]
    SameUser,
    /// Test hook: expect this uid instead.
    ExpectUid(u32),
}

/// Tunables of a client. The defaults are the protocol's.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// Peer uid rule.
    pub peer_check: PeerCheck,
    /// Timeout of ordinary requests (30 s).
    pub request_timeout: Duration,
    /// Timeout of `prompt_and_wait` and `wait_for_idle` (600 s).
    pub long_request_timeout: Duration,
    /// How long to wait for `daemon_hello` after connecting (15 s).
    pub hello_timeout: Duration,
    /// How long to wait for a spawned daemon to listen (30 s).
    pub spawn_timeout: Duration,
    /// First reconnect delay (0.5 s).
    pub reconnect_min: Duration,
    /// Longest reconnect delay (10 s).
    pub reconnect_max: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            peer_check: PeerCheck::SameUser,
            request_timeout: Duration::from_secs(30),
            long_request_timeout: Duration::from_secs(600),
            hello_timeout: Duration::from_secs(15),
            spawn_timeout: Duration::from_secs(30),
            reconnect_min: Duration::from_millis(500),
            reconnect_max: Duration::from_secs(10),
        }
    }
}

/// State shared between the handles and the actor.
pub(crate) struct Shared {
    pub(crate) hello: Mutex<Hello>,
    pub(crate) state: watch::Sender<ConnState>,
    pub(crate) agent: broadcast::Sender<AgentFrame>,
    pub(crate) sessions: Mutex<Registry>,
}

struct Inner {
    tx: mpsc::UnboundedSender<Msg>,
    shared: Arc<Shared>,
    client_id: String,
    next_id: AtomicU64,
    options: ClientOptions,
}

/// A handle to the connection actor of one endpoint. Clones share the actor; the actor ends when the last handle
/// is dropped. The daemon keeps running.
#[derive(Clone)]
pub struct PrimeClient {
    inner: Arc<Inner>,
}

impl PrimeClient {
    /// Connects with the default options. Starts the daemon first when the endpoint allows it.
    ///
    /// # Errors
    ///
    /// See [`ClientError`]: `NotInstalled`, `Unreachable`, `Incompatible` or `PeerUid`.
    pub async fn connect(endpoint: Endpoint, client_id: String) -> Result<Self, ClientError> {
        Self::connect_with(endpoint, client_id, ClientOptions::default()).await
    }

    /// Connects with explicit options.
    ///
    /// # Errors
    ///
    /// Same as [`PrimeClient::connect`].
    pub async fn connect_with(
        endpoint: Endpoint,
        client_id: String,
        options: ClientOptions,
    ) -> Result<Self, ClientError> {
        let (link, spawned) = handshake::establish(&endpoint, &options, true).await?;
        let (state, _) = watch::channel(ConnState::Connected { generation: 1 });
        let (agent, _) = broadcast::channel(1024);
        let shared = Arc::new(Shared {
            hello: Mutex::new(link.hello.clone()),
            state,
            agent,
            sessions: Mutex::new(Registry::default()),
        });
        let (tx, rx) = mpsc::unbounded_channel();
        let actor =
            Actor::new(rx, endpoint, options.clone(), client_id.clone(), Arc::clone(&shared), spawned);
        tokio::spawn(actor.run(link));
        Ok(Self { inner: Arc::new(Inner { tx, shared, client_id, next_id: AtomicU64::new(1), options }) })
    }

    /// The `daemon_hello` of the current connection.
    #[must_use]
    pub fn hello(&self) -> Hello {
        self.inner.shared.hello.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Sends one command and returns the response data. Never retried after it was sent.
    ///
    /// # Errors
    ///
    /// `Rejected` for a refusal, `Timeout` when no answer comes in time, `ConnectionLost` when the connection ends
    /// first, `Busy` above 4096 requests in flight.
    pub async fn request(&self, command: Command) -> Result<Value, ClientError> {
        let id = format!("dirigent-{}", self.inner.next_id.fetch_add(1, Ordering::Relaxed));
        let envelope = envelope(&id, &self.inner.client_id, &command);
        let kind = RequestKind::of(envelope["command"]["type"].as_str().unwrap_or_default());
        let timeout = if kind == RequestKind::Long {
            self.inner.options.long_request_timeout
        } else {
            self.inner.options.request_timeout
        };
        let line = envelope.to_string();
        let (reply, answer) = oneshot::channel();
        let guard = ForgetOnDrop { tx: self.inner.tx.clone(), id: id.clone(), armed: true };
        self.inner
            .tx
            .send(Msg::Request { id, line, kind, reply })
            .map_err(|_| ClientError::ConnectionLost)?;
        let result = match tokio::time::timeout(timeout, answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(ClientError::ConnectionLost),
            Err(_) => Err(ClientError::Timeout),
        };
        guard.disarm_if_answered(&result);
        result
    }

    /// Frames of one session: events, binding, closure and `Lagged`. Replaces an earlier receiver for the same
    /// id. After `Lagged` frames were dropped; re-attach to catch up.
    #[must_use]
    pub fn session_frames(&self, active_session_id: &str) -> mpsc::Receiver<SessionFrame> {
        let (tx, rx) = mpsc::channel(SESSION_CHANNEL_CAPACITY + 1);
        self.inner
            .shared
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(active_session_id, tx);
        rx
    }

    /// Daemon-wide frames: roster, heartbeats, catalog, closing notices and reconnects.
    #[must_use]
    pub fn agent_frames(&self) -> broadcast::Receiver<AgentFrame> {
        self.inner.shared.agent.subscribe()
    }

    /// The connection state.
    #[must_use]
    pub fn state(&self) -> watch::Receiver<ConnState> {
        self.inner.shared.state.subscribe()
    }
}

/// Tells the actor to drop a pending request when the caller gives up or times out.
struct ForgetOnDrop {
    tx: mpsc::UnboundedSender<Msg>,
    id: String,
    armed: bool,
}

impl ForgetOnDrop {
    fn disarm_if_answered(mut self, result: &Result<Value, ClientError>) {
        if !matches!(result, Err(ClientError::Timeout)) {
            self.armed = false;
        }
    }
}

impl Drop for ForgetOnDrop {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.tx.send(Msg::Forget(std::mem::take(&mut self.id)));
        }
    }
}
