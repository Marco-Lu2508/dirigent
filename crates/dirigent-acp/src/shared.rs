//! State shared between the session handle, the connection task and the agent-facing handlers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use dirigent_types::{PermissionRequestId, SessionEventKind};
use tokio::sync::mpsc;

use crate::controls::ControlState;
use crate::event::AcpEvent;
use crate::mapping::Mapper;
use crate::permissions::Pending;

/// Locks a mutex, ignoring poisoning: the guarded data is plain bookkeeping that stays consistent.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Everything the connection callbacks and the session handle share.
pub(crate) struct Shared {
    /// Unbounded so that callbacks never wait on the consumer; a forwarder task feeds the bounded receiver.
    pub events: mpsc::UnboundedSender<AcpEvent>,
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
}

impl Shared {
    /// Creates the shared state for a session rooted at the canonical `cwd`.
    pub(crate) fn new(events: mpsc::UnboundedSender<AcpEvent>, cwd: PathBuf) -> Self {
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
        }
    }

    /// Queues a session event for the consumer. Never blocks.
    pub(crate) fn emit(&self, kind: SessionEventKind) {
        self.emit_event(AcpEvent::Update(kind));
    }

    /// Queues any event for the consumer. Never blocks; events sent after the receiver is gone are dropped.
    pub(crate) fn emit_event(&self, event: AcpEvent) {
        if self.events.send(event).is_err() {
            tracing::debug!("acp event receiver dropped; event discarded");
        }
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
