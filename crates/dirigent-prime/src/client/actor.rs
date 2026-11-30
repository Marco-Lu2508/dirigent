//! The connection actor: one task that owns the socket of one endpoint.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

use super::handshake::{Link, establish};
use super::lines::LineError;
use super::{AgentFrame, ClientError, ClientOptions, ConnState, MAX_IN_FLIGHT, Shared};
use crate::endpoint::Endpoint;
use crate::wire::inbound::Response;
use crate::wire::{Command, Inbound, envelope, parse_line};

/// What a request needs special handling for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestKind {
    Plain,
    /// `prompt_and_wait` and `wait_for_idle`: the long timeout applies.
    Long,
    RosterSubscribe,
    RosterUnsubscribe,
}

impl RequestKind {
    pub(crate) fn of(command_type: &str) -> Self {
        match command_type {
            "prompt_and_wait" | "wait_for_idle" => Self::Long,
            "roster_subscribe" => Self::RosterSubscribe,
            "roster_unsubscribe" => Self::RosterUnsubscribe,
            _ => Self::Plain,
        }
    }
}

type Reply = oneshot::Sender<Result<Value, ClientError>>;

/// A message from a handle to the actor.
pub(crate) enum Msg {
    Request {
        id: String,
        line: String,
        kind: RequestKind,
        reply: Reply,
    },
    /// The caller gave up on this request; a late response is dropped.
    Forget(String),
}

struct Pending {
    reply: Option<Reply>,
    kind: RequestKind,
}

enum Served {
    /// Every handle is gone.
    Closed,
    /// The connection ended.
    Lost,
}

pub(crate) struct Actor {
    rx: mpsc::UnboundedReceiver<Msg>,
    endpoint: Endpoint,
    options: ClientOptions,
    client_id: String,
    shared: Arc<Shared>,
    pending: HashMap<String, Pending>,
    roster: bool,
    we_spawned: bool,
    generation: u64,
    internal: u64,
}

impl Actor {
    pub(crate) fn new(
        rx: mpsc::UnboundedReceiver<Msg>,
        endpoint: Endpoint,
        options: ClientOptions,
        client_id: String,
        shared: Arc<Shared>,
        we_spawned: bool,
    ) -> Self {
        Self {
            rx,
            endpoint,
            options,
            client_id,
            shared,
            pending: HashMap::new(),
            roster: false,
            we_spawned,
            generation: 1,
            internal: 0,
        }
    }

    pub(crate) async fn run(mut self, mut conn: Link) {
        loop {
            if matches!(self.serve(&mut conn).await, Served::Closed) {
                return;
            }
            for (_, pending) in self.pending.drain() {
                if let Some(reply) = pending.reply {
                    let _ = reply.send(Err(ClientError::ConnectionLost));
                }
            }
            self.shared.state.send_replace(ConnState::Lost { since: Instant::now() });
            let Some(next) = self.reconnect().await else {
                return;
            };
            conn = next;
            self.generation += 1;
            *self.shared.hello.lock().unwrap_or_else(PoisonError::into_inner) = conn.hello.clone();
            self.shared.state.send_replace(ConnState::Connected { generation: self.generation });
            if self.roster {
                self.resubscribe(&mut conn).await;
            }
            let _ = self.shared.agent.send(AgentFrame::Reconnected { generation: self.generation });
        }
    }

    async fn serve(&mut self, conn: &mut Link) -> Served {
        loop {
            tokio::select! {
                msg = self.rx.recv() => match msg {
                    None => return Served::Closed,
                    Some(Msg::Forget(id)) => { self.pending.remove(&id); }
                    Some(Msg::Request { id, line: text, kind, reply }) => {
                        if self.pending.len() >= MAX_IN_FLIGHT {
                            let _ = reply.send(Err(ClientError::Busy));
                        } else {
                            self.pending.insert(id, Pending { reply: Some(reply), kind });
                            if write_line(conn, &text).await.is_err() {
                                return Served::Lost;
                            }
                        }
                    }
                },
                read = conn.reader.next_line() => match read {
                    Ok(Some(text)) => self.on_line(&text),
                    Ok(None) => return Served::Lost,
                    Err(LineError::TooLong) => {
                        tracing::warn!("Prime daemon sent a line over the size limit; resetting the connection");
                        return Served::Lost;
                    }
                    Err(LineError::Io(error)) => {
                        tracing::warn!(%error, "Prime daemon connection failed");
                        return Served::Lost;
                    }
                },
            }
        }
    }

    fn on_line(&mut self, text: &str) {
        match parse_line(text) {
            Err(error) => tracing::warn!(%error, "skipping an unreadable Prime frame"),
            Ok(Inbound::Response(response)) => self.on_response(response),
            Ok(inbound) => super::route::dispatch(&self.shared, inbound),
        }
    }

    fn on_response(&mut self, response: Response) {
        let Some(pending) = response.id.as_deref().and_then(|id| self.pending.remove(id)) else {
            tracing::debug!(id = ?response.id, "dropping a response nobody waits for");
            return;
        };
        let result = if response.success {
            match pending.kind {
                RequestKind::RosterSubscribe => self.roster = true,
                RequestKind::RosterUnsubscribe => self.roster = false,
                _ => {}
            }
            Ok(response.data)
        } else {
            Err(ClientError::Rejected {
                error: response.error.unwrap_or_default(),
                info: response.error_info,
            })
        };
        if let Some(reply) = pending.reply {
            let _ = reply.send(result);
        }
    }

    /// Renews the roster subscription on a new connection. The answer is ignored; `Reconnected` tells users to
    /// fetch a fresh snapshot.
    async fn resubscribe(&mut self, conn: &mut Link) {
        self.internal += 1;
        let id = format!("dirigent-resub-{}", self.internal);
        let frame = envelope(&id, &self.client_id, &Command::RosterSubscribe).to_string();
        self.pending.insert(id, Pending { reply: None, kind: RequestKind::RosterSubscribe });
        let _ = write_line(conn, &frame).await;
    }

    /// Reconnects with jittered, doubling backoff. `None` when every handle was dropped meanwhile.
    async fn reconnect(&mut self) -> Option<Link> {
        let mut delay = self.options.reconnect_min;
        loop {
            fail_requests_while(&mut self.rx, tokio::time::sleep(jitter(delay))).await?;
            let attempt = establish(&self.endpoint, &self.options, self.we_spawned);
            match fail_requests_while(&mut self.rx, attempt).await? {
                Ok((conn, _)) => return Some(conn),
                Err(error) => {
                    tracing::debug!(%error, "Prime daemon reconnect failed");
                    delay = (delay * 2).min(self.options.reconnect_max);
                }
            }
        }
    }
}

async fn write_line(conn: &mut Link, text: &str) -> std::io::Result<()> {
    let mut bytes = Vec::with_capacity(text.len() + 1);
    bytes.extend_from_slice(text.as_bytes());
    bytes.push(b'\n');
    conn.writer.write_all(&bytes).await?;
    conn.writer.flush().await
}

/// Waits for `fut` while answering every incoming request with `ConnectionLost`. `None` when the handles are gone.
async fn fail_requests_while<T>(
    rx: &mut mpsc::UnboundedReceiver<Msg>,
    fut: impl Future<Output = T>,
) -> Option<T> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            out = &mut fut => return Some(out),
            msg = rx.recv() => match msg {
                None => return None,
                Some(Msg::Request { reply, .. }) => { let _ = reply.send(Err(ClientError::ConnectionLost)); }
                Some(Msg::Forget(_)) => {}
            },
        }
    }
}

/// Delay plus up to 25 % extra, from the clock's sub-second noise.
fn jitter(delay: Duration) -> Duration {
    let noise =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos())
            % 1000;
    delay + delay / 4 * noise / 1000
}
