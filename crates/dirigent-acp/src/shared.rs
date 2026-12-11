//! State shared between the session handle, the connection task and the agent-facing handlers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use dirigent_types::{PermissionRequestId, SessionEventKind};
use tokio::sync::{mpsc, oneshot};

use crate::controls::ControlState;
use crate::event::AcpEvent;
use crate::mapping::Mapper;
use crate::permissions::Pending;

/// Locks a mutex, ignoring poisoning: the guarded data is plain bookkeeping that stays consistent.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One item on the internal event channel: an event for the consumer, or a flush marker the forwarder
/// acknowledges once every event queued before it sits in the bounded consumer channel. The marker is the
/// turn-end barrier: the prompt task flushes after its final emits (`PermissionResolved`, mapper flush) and
/// only then answers, so the consumer drains a channel that already holds the whole tail when it finishes
/// the turn — nothing of the turn lands after the consumer's `Idle`.
#[derive(Debug)]
pub(crate) enum InternalEvent {
    /// An event for the consumer, in emission order. Boxed: `Update` carries a whole
    /// `SessionEventKind`, and the marker must not inflate every queue slot to its size.
    Event(Box<AcpEvent>),
    /// Flush marker; the forwarder answers on this channel after forwarding everything queued before it.
    Flush(oneshot::Sender<()>),
}

/// Everything the connection callbacks and the session handle share.
pub(crate) struct Shared {
    /// Unbounded so that callbacks never wait on the consumer; a forwarder task feeds the bounded receiver.
    pub events: mpsc::UnboundedSender<InternalEvent>,
    /// Chunk id bookkeeping for the update mapping.
    pub mapper: Mutex<Mapper>,
    /// Permission requests waiting for an answer.
    pub pending: Mutex<HashMap<PermissionRequestId, Pending>>,
    /// True while a prompt turn runs.
    pub busy: AtomicBool,
    /// True once the agent process has exited or the session was shut down.
    pub closed: AtomicBool,
    /// True while the replay of a restored session is dropped (`session/load` of a resume).
    pub muted: AtomicBool,
    /// What the agent reports as session controls, and the snapshot last announced.
    pub controls: Mutex<ControlState>,
    /// Paths of host writes the user allowed for the rest of this session (`allow_always`).
    pub allowed_writes: Mutex<std::collections::HashSet<PathBuf>>,
    /// Canonical session working directory; agent file access is confined to it.
    pub cwd: PathBuf,
    /// Whether host file access may be served from the local disk at all. `false` for a remotely wrapped
    /// agent (no advertised client file system, `cwd` is a far-side path): file calls are answered as
    /// unsupported and never resolved against the local disk.
    pub host_fs: bool,
}

impl Shared {
    /// Creates the shared state for a session rooted at the canonical `cwd`. `host_fs` is false when the
    /// agent runs remotely and must not be offered (or silently given) local file access.
    pub(crate) fn new(events: mpsc::UnboundedSender<InternalEvent>, cwd: PathBuf, host_fs: bool) -> Self {
        Self {
            events,
            mapper: Mutex::new(Mapper::default()),
            pending: Mutex::new(HashMap::new()),
            busy: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            controls: Mutex::new(ControlState::default()),
            allowed_writes: Mutex::new(std::collections::HashSet::new()),
            cwd,
            host_fs,
        }
    }

    /// Queues a session event for the consumer. Never blocks.
    pub(crate) fn emit(&self, kind: SessionEventKind) {
        self.emit_event(AcpEvent::Update(kind));
    }

    /// Queues any event for the consumer. Never blocks; events sent after the receiver is gone are dropped.
    pub(crate) fn emit_event(&self, event: AcpEvent) {
        if self.events.send(InternalEvent::Event(Box::new(event))).is_err() {
            tracing::debug!("acp event receiver dropped; event discarded");
        }
    }

    /// Acknowledged drain: queues a flush marker behind everything emitted so far and waits until the
    /// forwarder has handed those events to the bounded consumer channel. When this resolves, a consumer
    /// that drains its channel sees the complete tail (final chunks, `PermissionResolved` from
    /// `cancel_all`, the mapper's turn flush) — the turn-end barrier of [`InternalEvent::Flush`]. If the
    /// forwarder is gone, the marker can never be acknowledged and this returns at once.
    pub(crate) async fn flush_ack(&self) {
        let (ack_tx, ack_rx) = oneshot::channel();
        if self.events.send(InternalEvent::Flush(ack_tx)).is_err() {
            return;
        }
        let _ = ack_rx.await;
    }

    /// Marks the session closed and emits `Exited` exactly once. Returns `false` if it was already closed.
    pub(crate) fn close(&self, reason: String) -> bool {
        if self.closed.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.emit_event(AcpEvent::Exited { reason });
        true
    }
}
