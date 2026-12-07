//! Types of the delegation service that the server and the tests share: the outcome of a delegation, the one summary
//! item the parent gets, and the sink that receives progress and summaries.
//!
//! Delivery policy (bounded, never unbounded): progress is lossy and never waits, the summary is never dropped. A sink
//! implements `progress` as a non-blocking call (drop when it cannot take the event) and `summary` as an `async`
//! call that may wait for room. [`ChannelSink`] is the reference implementation on a bounded `tokio::sync::mpsc`
//! channel: `try_send` for progress (dropped when full), `send().await` for the summary.

use dirigent_types::{DelegationId, OrchEvent, SessionId};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// How a delegation ended. Wire form `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationOutcome {
    /// The child finished its work.
    Done,
    /// The child failed, refused, or its event stream broke.
    Failed,
    /// The user, the parent or the global halt stopped the child.
    Stopped,
    /// A budget limit stopped the child.
    BudgetExceeded,
}

/// The single item the parent session gets for a delegation, written when the delegation ends. The full child
/// transcript stays in the child session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationSummary {
    /// The delegation.
    pub delegation: DelegationId,
    /// The session that delegated.
    pub parent: SessionId,
    /// The child session.
    pub child: SessionId,
    /// How it ended.
    pub outcome: DelegationOutcome,
    /// Agent turns the child took.
    pub turns: u32,
    /// Redacted excerpt (at most 240 characters) of the child's last message.
    pub last_message_excerpt: Option<String>,
    /// Redacted excerpt (at most 240 characters) of the failure reason, if any.
    pub reason: Option<String>,
}

/// Receives what the delegation service publishes. Both methods must not call back into the service.
pub trait DelegationSink: Send + Sync + 'static {
    /// A progress event for the parent's stream. Lossy: an implementation that cannot take it at once drops it, and
    /// it never blocks. Called while the service holds its registry lock, which orders progress before the summary.
    fn progress(&self, parent: &SessionId, event: OrchEvent);

    /// The summary item of an ended delegation. Called exactly once per delegation whose child session was spawned (a spawn failure has no child and is
    /// reported to the caller of `start` instead); may wait for room.
    fn summary(&self, summary: DelegationSummary) -> BoxFuture<'_, ()>;
}

/// What a [`ChannelSink`] sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Published {
    /// A progress event of the parent's stream.
    Progress(SessionId, OrchEvent),
    /// The summary of an ended delegation.
    Summary(DelegationSummary),
}

/// A [`DelegationSink`] on a bounded channel: progress is dropped when the channel is full, the summary waits.
#[derive(Debug, Clone)]
pub struct ChannelSink {
    tx: mpsc::Sender<Published>,
}

impl ChannelSink {
    /// A sink and the receiver of what it publishes; `capacity` is the bound of the channel.
    #[must_use]
    pub fn new(capacity: usize) -> (Self, mpsc::Receiver<Published>) {
        let (tx, rx) = mpsc::channel(capacity.max(1));
        (Self { tx }, rx)
    }
}

impl DelegationSink for ChannelSink {
    fn progress(&self, parent: &SessionId, event: OrchEvent) {
        // Full or closed: the event is dropped on purpose (documented policy).
        let _ = self.tx.try_send(Published::Progress(parent.clone(), event));
    }

    fn summary(&self, summary: DelegationSummary) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // A closed receiver means nobody listens any more; there is nothing left to deliver to.
            let _ = self.tx.send(Published::Summary(summary)).await;
        })
    }
}
