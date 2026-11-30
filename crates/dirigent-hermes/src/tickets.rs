//! `hermes gateway tickets --serve`: a long-lived child that mints single-use tickets, one JSON line per request.
//! Requests are sequential under a lock; replies are matched by id. Ticket values never reach logs or errors.

use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;

use crate::config::HermesInstanceConfig;
use crate::error::HermesError;
use crate::ticket::Ticket;
use crate::transport::{hermes_command, spawn_error, spawn_retrying, to_tokio};

/// Purpose of a ticket, as Hermes names it on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketPurpose {
    /// Interactive gateway channel (WebSocket).
    Interactive,
    /// Native HTTP routes (`x-hermes-gateway-ticket`).
    NativeHttp,
    /// Creating a profile through the native HTTP routes.
    NativeProfileCreate,
    /// Reading or editing the profile registry through the native HTTP routes.
    NativeProfileRegistry,
}

impl TicketPurpose {
    /// The purpose string sent in a request line.
    #[must_use]
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::NativeHttp => "native-http",
            Self::NativeProfileCreate => "native-profile-create",
            Self::NativeProfileRegistry => "native-profile-registry",
        }
    }
}

/// Why one request failed. `Dead` means the child is gone or its stream is unusable, so a restart may help.
enum Failure {
    Dead,
    Refused(String),
}

/// A running `tickets --serve` child with its pipes.
struct Serve {
    // Held so the child lives as long as the pipes; dropping it kills the process (`kill_on_drop`).
    #[expect(dead_code, reason = "kept alive for kill_on_drop, never read")]
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Serve {
    async fn spawn(cfg: &HermesInstanceConfig) -> Result<Self, HermesError> {
        let args = vec!["gateway".to_owned(), "tickets".to_owned(), "--serve".to_owned()];
        let mut process = to_tokio(&hermes_command(cfg, &args));
        // stderr is discarded: it may echo request details, and Dirigent never logs child output here.
        process.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        let mut child = spawn_retrying(&mut process).await.map_err(spawn_error)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(HermesError::Protocol("ticket source has no stdio pipes".into()));
        };
        let mut serve = Self { child, stdin, stdout: BufReader::new(stdout), next_id: 1 };
        let hello = serve
            .read_line()
            .await
            .map_err(|_| HermesError::Ticket("ticket source sent no hello line".into()))?;
        let parsed: serde_json::Value = serde_json::from_str(hello.trim())
            .map_err(|_| HermesError::Protocol("ticket source hello line is not JSON".into()))?;
        if !parsed.is_object() {
            return Err(HermesError::Protocol("ticket source hello line is not an object".into()));
        }
        Ok(serve)
    }

    async fn read_line(&mut self) -> Result<String, Failure> {
        let mut line = String::new();
        let read = self.stdout.read_line(&mut line).await.map_err(|_| Failure::Dead)?;
        if read == 0 {
            return Err(Failure::Dead);
        }
        Ok(line)
    }

    async fn request(&mut self, purpose: TicketPurpose, profile: Option<&str>) -> Result<Ticket, Failure> {
        let id = self.next_id;
        self.next_id += 1;
        let mut body = serde_json::json!({ "id": id, "purpose": purpose.wire_name() });
        if let Some(name) = profile {
            body["profile"] = serde_json::Value::String(name.to_owned());
        }
        let mut line = body.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).await.map_err(|_| Failure::Dead)?;
        self.stdin.flush().await.map_err(|_| Failure::Dead)?;
        loop {
            let text = self.read_line().await?;
            let reply: serde_json::Value = serde_json::from_str(text.trim()).map_err(|_| Failure::Dead)?;
            if reply.get("id").and_then(serde_json::Value::as_u64) != Some(id) {
                continue;
            }
            if reply.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
                let message =
                    reply.get("error").and_then(serde_json::Value::as_str).unwrap_or("request refused");
                return Err(Failure::Refused(message.to_owned()));
            }
            let value = reply
                .get("ticket")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| Failure::Refused("reply carried no ticket".to_owned()))?;
            return Ok(Ticket::new(value.to_owned()));
        }
    }
}

/// Mints tickets through a `hermes gateway tickets --serve` child.
pub struct TicketSource {
    cfg: HermesInstanceConfig,
    serve: Mutex<Option<Serve>>,
}

impl TicketSource {
    /// Starts the ticket child for an instance and reads its hello line.
    pub async fn spawn(cfg: &HermesInstanceConfig) -> Result<Self, HermesError> {
        let serve = Serve::spawn(cfg).await?;
        Ok(Self { cfg: cfg.clone(), serve: Mutex::new(Some(serve)) })
    }

    /// Mints one single-use ticket. If the child exits, it is restarted once and the request retried; a second exit
    /// fails with `HermesError::Ticket`. Hermes refusals fail at once without a restart.
    pub async fn mint(&self, purpose: TicketPurpose, profile: Option<&str>) -> Result<Ticket, HermesError> {
        let mut slot = self.serve.lock().await;
        let mut restarted = false;
        loop {
            if slot.is_none() {
                *slot = Some(Serve::spawn(&self.cfg).await?);
            }
            let Some(serve) = slot.as_mut() else {
                return Err(HermesError::Ticket("ticket source unavailable".to_owned()));
            };
            match serve.request(purpose, profile).await {
                Ok(ticket) => return Ok(ticket),
                Err(Failure::Refused(message)) => return Err(HermesError::Ticket(message)),
                Err(Failure::Dead) => {
                    tracing::warn!(instance = %self.cfg.id, "ticket source exited");
                    *slot = None;
                    if restarted {
                        return Err(HermesError::Ticket(
                            "ticket source exited again after restart".to_owned(),
                        ));
                    }
                    restarted = true;
                }
            }
        }
    }
}
