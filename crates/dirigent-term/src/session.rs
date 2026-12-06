//! A single terminal session: the PTY child, its emulator and the frame ring, run as one tokio task.
//!
//! # Design of the actor loop
//!
//! States the actor reports:
//!
//! - `Running`: the child is alive; the actor reads output, feeds the emulator and publishes one frame per read.
//! - `Exited`: the child was reaped (`try_wait` returned its status). Output still in the PTY is read until EOF, the
//!   screen stays readable, and the actor keeps running until the command channel is closed.
//! - `Closed`: teardown ran; the actor publishes `Closed` and its task returns.
//!
//! Who closes what, in this order:
//!
//! 1. The manager owns the only command sender. Dropping it (by `close`, or by dropping the manager) is the one signal
//!    that ends a terminal. The actor never closes its own command channel.
//! 2. Teardown, if the child has not exited: `SIGHUP` to the process group, wait up to `HUP_GRACE` for the reap.
//! 3. Teardown, always: `SIGKILL` to the process group, so background jobs the shell left behind die too. If the
//!    child was not reaped yet, wait up to `KILL_WAIT` for it.
//! 4. Teardown ends with state `Closed` and a `Closed` event. The `PtyChild` is dropped when the task returns, and its
//!    `Drop` sends one more group kill. `ActorHandle::join` completes only after all of this.
//! 5. The actor never waits on subscribers. Frames go out with `broadcast::Sender::send`, which does not block; a send
//!    with no receiver is ignored; a slow receiver gets `Lagged` on its own side.
//!
//! Output path: read up to `OUTPUT_CHUNK` bytes, feed the emulator, build one frame with the next `seq`, push it into
//! the ring (bounded by `RING_FRAMES` frames and `RING_BYTES` of estimated size), then broadcast it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dirigent_types::{TermFrame, TermSize, TermSnapshot, TerminalEvent, TerminalId, TerminalState};
use rustix::process::Signal;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::emulator::{Emulator, GridPoint};
use crate::error::TermError;
use crate::frame::{build_frame, build_snapshot};
use crate::limits::{OUTPUT_CAP_BYTES_PER_SEC, READ_BUF, RING_BYTES, RING_FRAMES, Throttle};
use crate::spawn::PtyChild;

/// Largest text returned by one extraction.
pub const MAX_EXTRACT_BYTES: usize = 64 * 1024;
/// Capacity of the command channel of one terminal.
const COMMAND_QUEUE: usize = 64;

/// Time the child has to exit after `SIGHUP` before teardown continues.
const HUP_GRACE: Duration = Duration::from_millis(500);
/// Time the child has to be reaped after `SIGKILL`.
const KILL_WAIT: Duration = Duration::from_secs(1);
/// Interval at which the actor checks whether the child has exited.
const EXIT_POLL: Duration = Duration::from_millis(20);

/// A request handled by the actor, in arrival order.
pub enum Command {
    /// Write bytes to the PTY input.
    Write {
        /// Bytes to write.
        data: Vec<u8>,
        /// Receives the outcome of the write.
        reply: oneshot::Sender<Result<(), TermError>>,
    },
    /// Change the size of the PTY and the emulator.
    Resize {
        /// The new size, already validated by the caller.
        size: TermSize,
        /// Receives the outcome of the resize.
        reply: oneshot::Sender<Result<(), TermError>>,
    },
    /// Read the full visible screen.
    Snapshot {
        /// Receives the snapshot.
        reply: oneshot::Sender<TermSnapshot>,
    },
    /// Extract plain text from the screen.
    Extract {
        /// First cell.
        from: GridPoint,
        /// Last cell (exclusive column on its row).
        to: GridPoint,
        /// Receives the text.
        reply: oneshot::Sender<String>,
    },
}

/// State shared between the actor and the manager. Only the actor writes it.
pub struct Shared {
    /// Lifecycle state.
    pub state: TerminalState,
    /// Exit code once the child was reaped.
    pub exit_code: Option<i32>,
    /// Current size.
    pub size: TermSize,
    /// Frames kept for resume.
    pub ring: Ring,
}

/// Locks shared state; a poisoned lock still yields the data.
pub fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Frames of one terminal, oldest first, bounded by count and estimated bytes.
#[derive(Default)]
pub struct Ring {
    frames: VecDeque<(TermFrame, usize)>,
    bytes: usize,
}

impl Ring {
    /// Appends a frame and evicts the oldest frames until both bounds hold. The newest frame is always kept.
    pub fn push(&mut self, frame: TermFrame) {
        let weight = frame_weight(&frame);
        self.bytes += weight;
        self.frames.push_back((frame, weight));
        while self.frames.len() > 1 && (self.frames.len() > RING_FRAMES || self.bytes > RING_BYTES) {
            if let Some((_, old)) = self.frames.pop_front() {
                self.bytes -= old;
            }
        }
    }

    /// Frames with a `seq` greater than `seq`. Returns `None` when a frame after `seq` was already evicted, so the
    /// caller must send a snapshot instead. An empty ring yields `Some(vec![])`.
    #[must_use]
    pub fn since(&self, seq: u64) -> Option<Vec<TermFrame>> {
        let Some((oldest, _)) = self.frames.front() else {
            return Some(Vec::new());
        };
        if seq.saturating_add(1) < oldest.seq {
            return None;
        }
        Some(
            self.frames.iter().filter(|(frame, _)| frame.seq > seq).map(|(frame, _)| frame.clone()).collect(),
        )
    }
}

/// Estimate of the serialised size of a frame: text plus a fixed cost per row and per run.
fn frame_weight(frame: &TermFrame) -> usize {
    64 + frame
        .rows
        .iter()
        .map(|row| 16 + row.runs.iter().map(|run| 32 + run.text.len()).sum::<usize>())
        .sum::<usize>()
}

/// Handle the manager keeps for one actor.
pub struct ActorHandle {
    /// Command channel. Dropping every clone ends the actor.
    pub cmd: mpsc::Sender<Command>,
    /// Completes when the actor has torn down the child and returned.
    pub join: JoinHandle<()>,
    /// Lifecycle and frame ring, read by the manager without going through the actor.
    pub shared: Arc<Mutex<Shared>>,
}

/// The per-terminal task. Construct it with [`TerminalActor::spawn`].
pub struct TerminalActor {
    id: TerminalId,
    child: PtyChild,
    emu: Emulator,
    events: broadcast::Sender<TerminalEvent>,
    /// Raw PTY bytes, one chunk per read, sent before the frame of the same read (P2 TERM13 output tap).
    raw: broadcast::Sender<Arc<[u8]>>,
    shared: Arc<Mutex<Shared>>,
    seq: u64,
    exited: bool,
    throttle: Throttle,
    /// While set, the PTY is not read before this instant (output throttle).
    resume_at: Option<tokio::time::Instant>,
}

impl TerminalActor {
    /// Starts the actor for `child` and returns its handle. Must run inside a tokio runtime.
    pub fn spawn(
        id: TerminalId,
        child: PtyChild,
        emulator: Emulator,
        frames: broadcast::Sender<TerminalEvent>,
        raw: broadcast::Sender<Arc<[u8]>>,
    ) -> ActorHandle {
        let (cmd, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
        let shared = Arc::new(Mutex::new(Shared {
            state: TerminalState::Running,
            exit_code: None,
            size: emulator.size(),
            ring: Ring::default(),
        }));
        let actor = Self {
            id,
            child,
            emu: emulator,
            events: frames,
            raw,
            shared: Arc::clone(&shared),
            seq: 0,
            exited: false,
            throttle: Throttle::new(OUTPUT_CAP_BYTES_PER_SEC, Instant::now()),
            resume_at: None,
        };
        let join = tokio::spawn(actor.run(cmd_rx));
        ActorHandle { cmd, join, shared }
    }

    async fn run(mut self, mut cmd_rx: mpsc::Receiver<Command>) {
        let mut buf = vec![0_u8; READ_BUF];
        let mut reading = true;
        let mut tick = tokio::time::interval(EXIT_POLL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let gate = self.resume_at.unwrap_or_else(tokio::time::Instant::now);
            tokio::select! {
                biased;
                cmd = cmd_rx.recv() => {
                    let Some(command) = cmd else {
                        self.teardown().await;
                        return;
                    };
                    self.handle(command).await;
                }
                () = tokio::time::sleep_until(gate), if self.resume_at.is_some() => {
                    self.resume_at = None;
                }
                read = self.child.read(&mut buf), if reading && self.resume_at.is_none() => match read {
                    Ok(n) if n > 0 => self.on_output(&buf[..n]),
                    // End of file or a read error: no more output. The child may still be running.
                    _ => reading = false,
                },
                _ = tick.tick(), if !self.exited => self.poll_exit(),
            }
        }
    }

    /// Feeds one read into the emulator, publishes the frame it produced, and sets the output pause the throttle asks for.
    fn on_output(&mut self, bytes: &[u8]) {
        let pause = self.throttle.take(bytes.len(), Instant::now());
        if !pause.is_zero() {
            self.resume_at = Some(tokio::time::Instant::now() + pause);
        }
        // Raw tap for consumers that keep the byte stream (script runs). No receiver is a normal state.
        let _ = self.raw.send(Arc::from(bytes));
        self.emu.feed(bytes);
        self.seq += 1;
        let frame = build_frame(self.seq, &mut self.emu);
        lock(&self.shared).ring.push(frame.clone());
        // No receiver is a normal state (nobody attached); the send error is ignored on purpose.
        let _ = self.events.send(TerminalEvent::Frame(self.id.clone(), frame));
    }

    /// Reaps the child if it has exited and announces the state change once.
    fn poll_exit(&mut self) {
        if let Some(code) = self.child.try_wait() {
            self.exited = true;
            self.record_exit(code);
        }
    }

    /// Stores the exit state and announces it.
    fn record_exit(&mut self, code: i32) {
        {
            let mut shared = lock(&self.shared);
            shared.state = TerminalState::Exited;
            shared.exit_code = Some(code);
        }
        let _ = self.events.send(TerminalEvent::StateChanged(self.id.clone(), TerminalState::Exited));
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::Write { data, reply } => {
                let _ = reply.send(self.child.write_all(&data).await);
            }
            Command::Resize { size, reply } => {
                let result = self.child.resize(size);
                if result.is_ok() {
                    self.emu.resize(size);
                    lock(&self.shared).size = size;
                }
                let _ = reply.send(result);
            }
            Command::Snapshot { reply } => {
                let _ = reply.send(build_snapshot(self.seq, &self.emu));
            }
            Command::Extract { from, to, reply } => {
                let _ = reply.send(self.emu.text_range(from, to, MAX_EXTRACT_BYTES));
            }
        }
    }

    /// Ends the child and its process group, in the order of the module doc. Publishes `Closed` last.
    async fn teardown(&mut self) {
        if !self.exited {
            let _ = self.child.signal_group(Signal::HUP);
            self.wait_exit(HUP_GRACE).await;
        }
        // Kill the group even when the shell exited: background jobs it left behind hold the terminal.
        let _ = self.child.signal_group(Signal::KILL);
        if !self.exited {
            self.wait_exit(KILL_WAIT).await;
        }
        lock(&self.shared).state = TerminalState::Closed;
        let _ = self.events.send(TerminalEvent::Closed(self.id.clone()));
    }

    /// Polls for the child's exit until `limit` elapses.
    async fn wait_exit(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        while !self.exited {
            self.poll_exit();
            if self.exited || Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(EXIT_POLL).await;
        }
    }
}
