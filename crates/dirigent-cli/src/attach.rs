//! `dirigent attach`: replays a session's events from a sequence cursor, then follows them live (PLAT-04, D9).
//!
//! The cursor is the last sequence number applied. `--from N` prints event `N` first, so the first `resume` asks for
//! the events after `N - 1`. A dropped socket is resumed from the last applied sequence number, with at most
//! [`RECONNECT_DELAYS`] attempts, then the command exits `3`. A message whose sequence number is not greater than the
//! cursor is dropped and counted, so an event delivered twice is printed once. Buffering is bounded: one message is
//! read, applied and written before the next one is read.

use std::future::Future;
use std::io::{self, Write};
use std::path::PathBuf;
use std::pin::pin;
use std::time::Duration;

use clap::Args;
use dirigent_protocol::ws::ServerMessage;
use dirigent_types::{SessionEventKind, SessionState, TranscriptItem};

use crate::client::{self, ClientError, Events, Session};
use crate::config;
use crate::exit::Exit;

/// Delays before reconnect attempts 1 to 5. A dropped socket gets one attempt per entry, then exit `3`.
pub const RECONNECT_DELAYS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

/// Arguments of `dirigent attach`.
#[derive(Debug, Args)]
pub struct AttachArgs {
    /// Session to attach to, by identifier.
    session: String,
    /// First sequence number to print. Events before it are not replayed.
    #[arg(long, value_name = "SEQ", default_value_t = 0)]
    from: u64,
    /// Print one NDJSON line per event of the session instead of the assistant text.
    #[arg(long)]
    json: bool,
}

/// What [`follow`] needs besides the session: the first sequence to print, the output mode and the reconnect delays.
#[derive(Debug, Clone)]
pub struct Options {
    /// First sequence number to print.
    pub from: u64,
    /// NDJSON output when true, assistant text otherwise.
    pub json: bool,
    /// Delay before each reconnect attempt; the list length is the number of attempts.
    pub backoff: Vec<Duration>,
}

/// Position in the event stream: what has been applied, and whether the session was idle at the last applied event.
struct Cursor {
    /// Last sequence number applied (printed or deliberately skipped by the session filter).
    last: u64,
    /// Sequence number of the latest event when the current connection opened (from `Hello`).
    live_at: u64,
    /// The last state change of the session was `idle`.
    idle: bool,
    /// Messages dropped because their sequence number was not greater than `last`.
    duplicates: u64,
}

impl Cursor {
    fn new(last: u64) -> Self {
        Self { last, live_at: last, idle: false, duplicates: 0 }
    }

    /// Accepts a message with sequence number `seq`, or counts it as a duplicate.
    fn accept(&mut self, seq: u64) -> bool {
        if seq <= self.last {
            self.duplicates += 1;
            return false;
        }
        self.last = seq;
        true
    }

    /// The replay reached the live point and the session is idle: nothing more to follow.
    fn finished(&self) -> bool {
        self.idle && self.last >= self.live_at
    }
}

/// Runs `dirigent attach`. `url_flag` and `token_file` are the global flags of the shell.
pub async fn run(args: AttachArgs, url_flag: Option<String>, token_file: Option<PathBuf>) -> Exit {
    let mut stderr = io::stderr();
    let cfg = match config::from_process(url_flag, token_file) {
        Ok(cfg) => cfg,
        Err(err) => {
            let _ = writeln!(stderr, "dirigent: {err}");
            return Exit::Usage;
        }
    };
    if cfg.url.scheme() != "http" {
        let _ = writeln!(stderr, "dirigent: only http:// server URLs are supported by this build");
        return Exit::Usage;
    }
    let session = match Session::open(cfg.url.clone(), &cfg.token).await {
        Ok(session) => session,
        Err(err) => return fail_code(&err, &mut stderr),
    };
    let opts = Options { from: args.from, json: args.json, backoff: RECONNECT_DELAYS.to_vec() };
    let cancel = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    let mut stdout = io::stdout();
    follow(&session, &args.session, &opts, cancel, &mut stdout, &mut stderr).await
}

/// Reports a client error on stderr and maps it to an exit code. A refused token is a usage error.
fn fail_code<E: Write>(err: &ClientError, stderr: &mut E) -> Exit {
    let _ = writeln!(stderr, "dirigent: {err}");
    match err {
        ClientError::Rejected => Exit::Usage,
        _ => Exit::Unreachable,
    }
}

/// Opens the event socket, reads `Hello` (the live point) and asks for the events after the cursor.
async fn open(session: &Session, cur: &mut Cursor) -> Result<Events, ClientError> {
    let mut events = session.events().await?;
    cur.live_at = client::read_hello(&mut events).await?;
    client::send_resume(&mut events, cur.last).await?;
    Ok(events)
}

/// Replays and follows the events of `session_id` until the session is idle at the live point, the output fails, the
/// reconnect attempts run out (exit `3`) or `cancel` completes (exit `0`, no further requests).
pub async fn follow<W, E, C>(
    session: &Session,
    session_id: &str,
    opts: &Options,
    cancel: C,
    out: &mut W,
    stderr: &mut E,
) -> Exit
where
    W: Write,
    E: Write,
    C: Future<Output = ()>,
{
    let mut cancel = pin!(cancel);
    let mut cur = Cursor::new(opts.from.saturating_sub(1));
    let mut events = match open(session, &mut cur).await {
        Ok(events) => events,
        Err(err) => return fail_code(&err, stderr),
    };
    let mut failures = 0usize;
    loop {
        if cur.finished() {
            return summary(&cur, stderr, Exit::Completed);
        }
        let next = tokio::select! {
            () = &mut cancel => return summary(&cur, stderr, Exit::Completed),
            msg = client::next_message(&mut events) => msg,
        };
        match next {
            Ok(Some(msg)) => {
                if apply(&msg, session_id, opts.json, &mut cur, out, stderr).is_err() {
                    return Exit::Usage;
                }
            }
            // The socket dropped or the frame was unreadable: resume from the cursor, one delay per attempt.
            Ok(None) | Err(_) => loop {
                let Some(delay) = opts.backoff.get(failures).copied() else {
                    let _ = writeln!(stderr, "dirigent: giving up after {failures} failed reconnects");
                    return summary(&cur, stderr, Exit::Unreachable);
                };
                tokio::select! {
                    () = &mut cancel => return summary(&cur, stderr, Exit::Completed),
                    () = tokio::time::sleep(delay) => {}
                }
                match open(session, &mut cur).await {
                    Ok(reopened) => {
                        events = reopened;
                        failures = 0;
                        break;
                    }
                    Err(_) => failures += 1,
                }
            },
        }
    }
}

/// Applies one server message to the cursor and writes what it prints.
fn apply<W: Write, E: Write>(
    msg: &ServerMessage,
    session_id: &str,
    json: bool,
    cur: &mut Cursor,
    out: &mut W,
    stderr: &mut E,
) -> io::Result<()> {
    match msg {
        ServerMessage::Event { seq, event } => {
            if !cur.accept(*seq) || event.session_id.as_str() != session_id {
                return Ok(());
            }
            if let SessionEventKind::StateChanged(state) = &event.kind {
                cur.idle = matches!(state, SessionState::Idle);
            }
            if json {
                serde_json::to_writer(&mut *out, msg).map_err(io::Error::other)?;
                writeln!(out)?;
            } else {
                match &event.kind {
                    SessionEventKind::AgentMessageChunk { text, .. } => out.write_all(text.as_bytes())?,
                    SessionEventKind::ItemAdded(TranscriptItem::Notice { text, .. }) => {
                        writeln!(stderr, "[notice] {text}")?;
                    }
                    _ => {}
                }
            }
        }
        ServerMessage::Global { seq, .. } => {
            cur.accept(*seq);
        }
        ServerMessage::Resync { server_seq } => {
            writeln!(stderr, "dirigent: the replay point is gone; continuing from event {server_seq}")?;
            cur.last = *server_seq;
        }
        ServerMessage::Hello { .. } | ServerMessage::Pong => {}
    }
    Ok(())
}

/// Writes the duplicate count (when any) and returns `code`.
fn summary<E: Write>(cur: &Cursor, stderr: &mut E, code: Exit) -> Exit {
    if cur.duplicates > 0 {
        let _ = writeln!(stderr, "dirigent: dropped {} duplicate or out-of-order event(s)", cur.duplicates);
    }
    code
}
