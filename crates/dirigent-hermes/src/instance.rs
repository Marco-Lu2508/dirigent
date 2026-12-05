//! One Hermes installation as Dirigent drives it: the gateway ensured through `attach --start`, an SSH forward for a
//! remote one, a WebSocket client that reconnects with a fresh ticket, and the native HTTP client. Nothing here logs
//! tickets, request parameters or Hermes' answers.

use std::io::{Error, ErrorKind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use reqwest::Url;
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::attach::{AttachVerdict, attach};
use crate::config::{HermesInstanceConfig, Transport};
use crate::error::HermesError;
use crate::gateway::{GatewayClient, GatewayOptions, PROTOCOL, ReconnectPolicy, TICKET_PROTOCOL_PREFIX};
use crate::native_http::NativeHttp;
use crate::ticket::Ticket;
use crate::tickets::{TicketPurpose, TicketSource};
use crate::tunnel::Tunnel;

/// The profile whose `attach` yields the installation's gateway; interactive tickets are valid for every profile.
const CONTROL_PROFILE: &str = "default";

/// Where the gateway listens, as the last `attach` reported it (through the SSH forward for a remote one).
struct Endpoint {
    ws_url: String,
    http_base: String,
    /// The ticket of the attach call; the first connection spends it.
    ticket: Option<Ticket>,
    /// Keeps the forward's handle for as long as the endpoint is used.
    _tunnel: Option<Tunnel>,
}

#[derive(Default)]
struct State {
    endpoint: Option<Endpoint>,
    tickets: Option<Arc<TicketSource>>,
    client: Option<Arc<GatewayClient>>,
    http: Option<Arc<NativeHttp>>,
    failures: u32,
    retry_at: Option<Instant>,
    last_error: String,
    last_repair: Option<Instant>,
}

impl State {
    /// Drops everything derived from the gateway's address, so the next use runs `attach --start` again.
    fn forget_gateway(&mut self) {
        self.endpoint = None;
        self.tickets = None;
        self.client = None;
        self.http = None;
    }
}

/// A Hermes installation: the control channel to its gateway, shared by every profile of it.
///
/// Nothing runs until the first `rpc()` or `http()`. Both are safe to call from many tasks at once; a connection
/// that is lost is replaced on the next call, and after failures further attempts wait out the [`ReconnectPolicy`].
pub struct HermesInstance {
    cfg: HermesInstanceConfig,
    policy: ReconnectPolicy,
    options: GatewayOptions,
    unreachable: Arc<AtomicBool>,
    state: Mutex<State>,
}

impl std::fmt::Debug for HermesInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HermesInstance").field("id", &self.cfg.id).finish_non_exhaustive()
    }
}

impl HermesInstance {
    /// An instance with the default backoff (1 s doubling to 30 s) and time limits. Does no I/O.
    #[must_use]
    pub fn new(cfg: HermesInstanceConfig) -> Self {
        Self::with_options(cfg, ReconnectPolicy::default(), GatewayOptions::default())
    }

    /// An instance with explicit backoff and time limits. Does no I/O.
    #[must_use]
    pub fn with_options(cfg: HermesInstanceConfig, policy: ReconnectPolicy, options: GatewayOptions) -> Self {
        Self {
            cfg,
            policy,
            options,
            unreachable: Arc::new(AtomicBool::new(false)),
            state: Mutex::new(State::default()),
        }
    }

    /// The configuration this instance was built from.
    #[must_use]
    pub fn config(&self) -> &HermesInstanceConfig {
        &self.cfg
    }

    /// The live WebSocket client. A closed connection is replaced here with a fresh ticket: through the known
    /// endpoint first, then through `attach --start` again (the gateway may have restarted on another port).
    pub async fn rpc(&self) -> Result<Arc<GatewayClient>, HermesError> {
        let mut state = self.state.lock().await;
        self.forget_if_unreachable(&mut state);
        if let Some(client) = &state.client
            && !client.is_closed()
        {
            return Ok(client.clone());
        }
        state.client = None;
        Self::wait_out_backoff(&state)?;
        let outcome = self.connect(&mut state).await;
        self.note(&mut state, outcome.as_ref().err());
        let client = outcome?;
        state.client = Some(client.clone());
        Ok(client)
    }

    /// The native HTTP client of the gateway listener. When a request finds the listener gone, the next call here
    /// attaches again.
    pub async fn http(&self) -> Result<Arc<NativeHttp>, HermesError> {
        let mut state = self.state.lock().await;
        self.forget_if_unreachable(&mut state);
        if let Some(http) = &state.http {
            return Ok(http.clone());
        }
        Self::wait_out_backoff(&state)?;
        let outcome = self.build_http(&mut state).await;
        self.note(&mut state, outcome.as_ref().err());
        let http = outcome?;
        state.http = Some(http.clone());
        Ok(http)
    }

    async fn connect(&self, state: &mut State) -> Result<Arc<GatewayClient>, HermesError> {
        if let Transport::Ssh(target) = &self.cfg.transport {
            target.check_control_path()?;
        }
        if state.endpoint.is_some() {
            match self.open_socket(state).await {
                Ok(client) => return Ok(client),
                Err(error) => {
                    tracing::debug!(instance = %self.cfg.id, %error, "known gateway endpoint failed, attaching again");
                    state.forget_gateway();
                }
            }
        }
        self.ensure_endpoint(state).await?;
        let outcome = self.open_socket(state).await;
        if outcome.is_err() {
            state.forget_gateway();
        }
        outcome
    }

    async fn open_socket(&self, state: &mut State) -> Result<Arc<GatewayClient>, HermesError> {
        let Some(endpoint) = state.endpoint.as_mut() else {
            return Err(HermesError::Protocol("no gateway endpoint is known".into()));
        };
        let url = endpoint.ws_url.clone();
        let attached = endpoint.ticket.take();
        let ticket = match attached {
            Some(ticket) => ticket,
            None => self.mint_interactive(state).await?,
        };
        match self.connect_with_ticket(&url, &ticket).await {
            Err(HermesError::Ticket(_)) => {
                tracing::debug!(instance = %self.cfg.id, "gateway refused the ticket, minting a new one");
                let fresh = self.mint_interactive(state).await?;
                self.connect_with_ticket(&url, &fresh).await
            }
            other => other,
        }
    }

    async fn connect_with_ticket(
        &self,
        url: &str,
        ticket: &Ticket,
    ) -> Result<Arc<GatewayClient>, HermesError> {
        let protocols = [PROTOCOL.to_owned(), format!("{TICKET_PROTOCOL_PREFIX}{}", ticket.expose())];
        GatewayClient::connect_with(url, &protocols, self.options.clone()).await.map(Arc::new)
    }

    async fn mint_interactive(&self, state: &mut State) -> Result<Ticket, HermesError> {
        self.ticket_source(state).await?.mint(TicketPurpose::Interactive, None).await
    }

    async fn build_http(&self, state: &mut State) -> Result<Arc<NativeHttp>, HermesError> {
        self.ensure_endpoint(state).await?;
        let tickets = self.ticket_source(state).await?;
        let Some(endpoint) = &state.endpoint else {
            return Err(HermesError::Protocol("no gateway endpoint is known".into()));
        };
        let http =
            NativeHttp::new(&endpoint.http_base, tickets)?.with_unreachable_flag(self.unreachable.clone());
        Ok(Arc::new(http))
    }

    /// Runs `attach --start` unless an endpoint is known. A ticket source needs a running gateway, so it comes later.
    async fn ensure_endpoint(&self, state: &mut State) -> Result<(), HermesError> {
        if state.endpoint.is_none() {
            let verdict = attach_started(&self.cfg).await?;
            state.endpoint = Some(endpoint_from(&self.cfg, verdict).await?);
        }
        Ok(())
    }

    async fn ticket_source(&self, state: &mut State) -> Result<Arc<TicketSource>, HermesError> {
        if let Some(source) = &state.tickets {
            return Ok(source.clone());
        }
        let source = Arc::new(TicketSource::spawn(&self.cfg).await?);
        state.tickets = Some(source.clone());
        Ok(source)
    }

    /// A request that found the gateway gone makes the next call attach again. Repairs are at least one backoff step
    /// apart, so a gateway that stays broken cannot cause a storm of attach calls.
    fn forget_if_unreachable(&self, state: &mut State) {
        if !self.unreachable.load(Ordering::SeqCst)
            || state.last_repair.is_some_and(|at| at.elapsed() < self.policy.initial)
        {
            return;
        }
        self.unreachable.store(false, Ordering::SeqCst);
        state.last_repair = Some(Instant::now());
        tracing::debug!(instance = %self.cfg.id, "a request could not reach the gateway, attaching again");
        state.forget_gateway();
    }

    /// Fails at once while the wait after the last failures has not passed, instead of hammering Hermes.
    fn wait_out_backoff(state: &State) -> Result<(), HermesError> {
        match state.retry_at {
            Some(retry_at) if Instant::now() < retry_at => {
                let seconds = (retry_at - Instant::now()).as_secs() + 1;
                Err(HermesError::Io(Error::new(
                    ErrorKind::NotConnected,
                    format!(
                        "the Hermes gateway is unavailable, next attempt in {seconds} s: {}",
                        state.last_error
                    ),
                )))
            }
            _ => Ok(()),
        }
    }

    fn note(&self, state: &mut State, failure: Option<&HermesError>) {
        let Some(error) = failure else {
            state.failures = 0;
            state.retry_at = None;
            state.last_error.clear();
            return;
        };
        state.failures = state.failures.saturating_add(1);
        let delay = self.policy.delay(state.failures);
        state.retry_at = Some(Instant::now() + delay);
        state.last_error = error.to_string();
        tracing::warn!(instance = %self.cfg.id, failures = state.failures, retry_in = ?delay, %error, "could not reach the Hermes gateway");
    }
}

/// `attach --start`, repeated once when Hermes reports the gateway absent or still starting (exit 5).
async fn attach_started(cfg: &HermesInstanceConfig) -> Result<AttachVerdict, HermesError> {
    match attach(cfg, CONTROL_PROFILE, true).await {
        Err(HermesError::Verdict { exit_code: 5, .. }) => {}
        other => return other,
    }
    match attach(cfg, CONTROL_PROFILE, true).await {
        Err(HermesError::Verdict { exit_code: 5, state, reason_code, message }) => {
            Err(HermesError::Verdict {
                exit_code: 5,
                state,
                reason_code,
                message: if message.is_empty() { "Hermes gateway did not start".to_owned() } else { message },
            })
        }
        other => other,
    }
}

/// Turns a ready verdict into an endpoint; for an SSH instance the remote loopback port is forwarded first.
async fn endpoint_from(cfg: &HermesInstanceConfig, verdict: AttachVerdict) -> Result<Endpoint, HermesError> {
    let bad = |what: &str| HermesError::Protocol(format!("the attach verdict {what}"));
    if !verdict.protocols.is_empty() && !verdict.protocols.iter().any(|protocol| protocol == PROTOCOL) {
        return Err(bad(&format!("does not list the {PROTOCOL} subprotocol")));
    }
    let mut url: Url = verdict
        .url
        .as_deref()
        .ok_or_else(|| bad("has no gateway URL"))?
        .parse()
        .map_err(|_| bad("has an invalid gateway URL"))?;
    if url.scheme() != "ws" {
        return Err(bad("names a gateway URL that is not a plain ws:// one"));
    }
    let tunnel = if let Transport::Ssh(target) = &cfg.transport {
        let remote = url.port().ok_or_else(|| bad("names a gateway URL without a port"))?;
        let tunnel = Tunnel::open(target, remote).await?;
        let local = tunnel.local_addr();
        url.set_ip_host(local.ip()).map_err(|()| bad("cannot be pointed at the SSH forward"))?;
        url.set_port(Some(local.port())).map_err(|()| bad("cannot be pointed at the SSH forward"))?;
        Some(tunnel)
    } else {
        None
    };
    let mut http = url.clone();
    http.set_scheme("http").map_err(|()| bad("has a URL that cannot be used for HTTP"))?;
    http.set_path("/");
    http.set_query(None);
    Ok(Endpoint { ws_url: url.into(), http_base: http.into(), ticket: verdict.ticket, _tunnel: tunnel })
}
