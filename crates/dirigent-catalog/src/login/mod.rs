//! Terminal sign-ins: the login runner.
//!
//! Some agents sign in only through their own command line: they print a link, wait for a code and exit 0 when it
//! is right. [`LoginRunner`] runs such a program on a pseudo-terminal (login CLIs refuse to run without one) and
//! turns it into events for a console in the browser: text with the escape sequences removed
//! ([`LoginEvent::Output`]), links ([`LoginEvent::Link`]) and the end ([`LoginEvent::Finished`], always the last).
//! A line typed in the browser goes to the program through [`LoginHandle::send_line`].
//!
//! - The program gets `PATH`, `HOME`, `LANG`, the proxy variables, `TERM=xterm-256color` and the variables named in
//!   its [`LoginCommand`]; nothing else of the server's environment.
//! - Cancel, the time limit, the program's exit (for what it left behind) and dropping the task kill its whole
//!   process group, so no helper process survives a sign-in.
//! - Typed text is never logged or stored, and the terminal's echo is off, so it does not come back as output.
//!   The `Debug` of a command shows variable names only.
//! - The terminal is read whatever the consumer of the events does. A consumer that falls behind receives merged
//!   output; one that stops reading costs one buffer. The end of the output stays in [`LoginHandle::status`].

mod ansi;
mod pty;

use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use pty_process::OwnedWritePty;
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, Notify, mpsc, watch};
use tracing::debug;

pub use ansi::{Cleaned, OutputFilter, find_urls, strip_ansi};
pub use dirigent_types::LoginEvent;

/// Longest line [`LoginHandle::send_line`] accepts. A terminal in line mode drops what exceeds 4,095 bytes.
const MAX_INPUT: usize = 4000;
/// How long a line may wait for a program that does not read its input.
const INPUT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long [`LoginHandle::cancel`] waits for the sign-in to end.
const CANCEL_WAIT: Duration = Duration::from_secs(5);

/// Limits of one sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginLimits {
    /// The program is killed after this long. Default: 10 minutes.
    pub timeout: Duration,
    /// How many bytes of the end of the output [`LoginHandle::status`] keeps. Default: 64 KiB.
    pub keep_output: usize,
}

impl Default for LoginLimits {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(600), keep_output: 64 * 1024 }
    }
}

/// The program of a sign-in and where and how it runs.
#[derive(Clone)]
pub struct LoginCommand {
    /// Names the sign-in in its events.
    pub login_id: String,
    /// The program: an agent's launch program.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// Variables added to the minimal environment, and winning over it. Values may be secrets: never printed.
    pub env: Vec<(String, String)>,
    /// The working directory: a neutral folder, not a project.
    pub cwd: PathBuf,
}

impl fmt::Debug for LoginCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.env.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("LoginCommand")
            .field("login_id", &self.login_id)
            .field("program", &self.program)
            .field("args", &self.args.len())
            .field("env", &names)
            .field("cwd", &self.cwd)
            .finish()
    }
}

/// Why a sign-in could not start, or could not take a line.
#[derive(Debug, thiserror::Error)]
pub enum LoginError {
    /// The terminal or the program could not be started.
    #[error("could not start the sign-in: {0}")]
    Spawn(String),
    /// The sign-in has ended.
    #[error("the sign-in is not running")]
    NotRunning,
    /// The line was refused. The reason never quotes it.
    #[error("input refused: {0}")]
    Refused(&'static str),
    /// The terminal did not take the line.
    #[error("the sign-in did not take the input: {0}")]
    Input(String),
}

/// What `logins/status` reports (the fields of the wire type of that name): whether the sign-in runs, how it ended
/// and the end of its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStatus {
    /// The program has not ended yet.
    pub running: bool,
    /// Whether it succeeded, once it has ended.
    pub ok: Option<bool>,
    /// The last [`LoginLimits::keep_output`] bytes of its cleaned output.
    pub output: String,
}

/// State shared by the handles and the supervising task.
struct Shared {
    id: String,
    keep: usize,
    status: watch::Sender<LoginStatus>,
    cancel: Notify,
    /// The input side of the terminal; taken away when the sign-in ends.
    writer: Mutex<Option<OwnedWritePty>>,
}

/// Appends `text` to `buffer` and keeps the last `keep` bytes, cut at a character boundary.
fn push_tail(buffer: &mut String, text: &str, keep: usize) {
    buffer.push_str(text);
    if buffer.len() > keep {
        let mut cut = buffer.len() - keep;
        while !buffer.is_char_boundary(cut) {
            cut += 1;
        }
        buffer.drain(..cut);
    }
}

/// Events waiting for the consumer. Consecutive output merges and stays within the cap, so a consumer that has
/// stopped reading costs no more than one buffer.
struct Outbox {
    queue: VecDeque<LoginEvent>,
    cap: usize,
    closed: bool,
}

impl Outbox {
    fn new(cap: usize) -> Self {
        Self { queue: VecDeque::new(), cap, closed: false }
    }

    fn push(&mut self, event: LoginEvent) {
        if self.closed {
            return;
        }
        let merged = match (self.queue.back_mut(), &event) {
            (Some(LoginEvent::Output { text: last, .. }), LoginEvent::Output { text, .. }) => {
                push_tail(last, text, self.cap);
                true
            }
            _ => false,
        };
        if !merged {
            self.queue.push_back(event);
        }
    }

    fn has_events(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The consumer is gone: nothing more is kept.
    fn close(&mut self) {
        self.closed = true;
        self.queue.clear();
    }

    /// Hands over as many events as the channel takes without waiting.
    fn flush(&mut self, events: &mpsc::Sender<LoginEvent>) {
        while let Some(event) = self.queue.pop_front() {
            match events.try_send(event) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(event)) => {
                    self.queue.push_front(event);
                    return;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => return self.close(),
            }
        }
    }

    fn send_one(&mut self, permit: mpsc::Permit<'_, LoginEvent>) {
        if let Some(event) = self.queue.pop_front() {
            permit.send(event);
        }
    }

    /// Waits for the consumer for every event that is left.
    async fn deliver_all(&mut self, events: &mpsc::Sender<LoginEvent>) {
        while let Some(event) = self.queue.pop_front() {
            if events.send(event).await.is_err() {
                break;
            }
        }
    }
}

/// Starts sign-in programs under one set of limits.
#[derive(Debug, Clone, Copy, Default)]
pub struct LoginRunner {
    limits: LoginLimits,
}

impl LoginRunner {
    /// A runner whose sign-ins obey `limits`.
    #[must_use]
    pub fn new(limits: LoginLimits) -> Self {
        Self { limits }
    }

    /// Starts `cmd` on a new pseudo-terminal and returns at once. Its events go to `events`; the last one is
    /// `Finished`, after which `events` is closed. The sign-in runs to its end even if every handle is dropped.
    pub async fn start(
        &self,
        cmd: LoginCommand,
        events: mpsc::Sender<LoginEvent>,
    ) -> Result<LoginHandle, LoginError> {
        let id = cmd.login_id.clone();
        let spawned = tokio::task::spawn_blocking(move || pty::spawn(&cmd))
            .await
            .map_err(|err| LoginError::Spawn(format!("the start was interrupted: {err}")))??;
        let pty::Spawned { reader, writer, child, group } = spawned;
        let (status, _) = watch::channel(LoginStatus { running: true, ok: None, output: String::new() });
        let shared = Arc::new(Shared {
            id,
            keep: self.limits.keep_output,
            status,
            cancel: Notify::new(),
            writer: Mutex::new(Some(writer)),
        });
        debug!(login = %shared.id, "sign-in started");
        tokio::spawn(pty::supervise(reader, child, group, Arc::clone(&shared), events, self.limits));
        Ok(LoginHandle { shared })
    }
}

/// A running or finished sign-in. Clones refer to the same sign-in.
#[derive(Clone)]
pub struct LoginHandle {
    shared: Arc<Shared>,
}

impl fmt::Debug for LoginHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginHandle").field("login_id", &self.shared.id).finish_non_exhaustive()
    }
}

impl LoginHandle {
    /// The id that the sign-in's events carry.
    #[must_use]
    pub fn login_id(&self) -> &str {
        &self.shared.id
    }

    /// Types one line into the program, as a user would who presses Enter after it. Line ends in `text` are
    /// dropped; other control characters and lines above 4,000 bytes are refused. The text is never logged.
    pub async fn send_line(&self, text: &str) -> Result<(), LoginError> {
        let line = text.trim_end_matches(['\r', '\n']);
        if line.len() > MAX_INPUT {
            return Err(LoginError::Refused("the line is too long"));
        }
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(LoginError::Refused("control characters are not accepted"));
        }
        let mut guard = self.shared.writer.lock().await;
        let Some(writer) = guard.as_mut().filter(|_| self.status().running) else {
            return Err(LoginError::NotRunning);
        };
        // Enter on a terminal is a carriage return; the line discipline turns it into a newline for line readers.
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\r');
        let write = async {
            writer.write_all(&bytes).await?;
            writer.flush().await
        };
        match tokio::time::timeout(INPUT_TIMEOUT, write).await {
            Ok(Ok(())) => {
                debug!(login = %self.shared.id, bytes = line.len(), "input forwarded");
                Ok(())
            }
            Ok(Err(_)) if !self.status().running => Err(LoginError::NotRunning),
            Ok(Err(err)) => Err(LoginError::Input(err.to_string())),
            Err(_) => Err(LoginError::Input("the program is not reading".to_owned())),
        }
    }

    /// Kills the program's whole process group and waits until the sign-in has ended. Does nothing after the end.
    pub async fn cancel(&self) {
        let mut ended = self.shared.status.subscribe();
        self.shared.cancel.notify_one();
        let _ = tokio::time::timeout(CANCEL_WAIT, ended.wait_for(|status| !status.running)).await;
    }

    /// The state and the end of the output, as of now.
    #[must_use]
    pub fn status(&self) -> LoginStatus {
        self.shared.status.borrow().clone()
    }

    /// Waits until the sign-in has ended and tells whether it succeeded. Events may still be on their way;
    /// `Finished` is the last of them.
    pub async fn wait(&self) -> bool {
        let mut ended = self.shared.status.subscribe();
        ended.wait_for(|status| !status.running).await.is_ok_and(|status| status.ok == Some(true))
    }
}
