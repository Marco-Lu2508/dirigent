//! Delegation service: child sessions of a parent agent (CO3). `service` starts and stops delegations, `forward`
//! folds the child's events into progress, `end` writes the one terminal state, `guard` refuses cycles and deep
//! chains, `types` holds the outcome, the summary and the sink.

mod end;
mod forward;
pub mod guard;
mod service;
pub mod types;

pub use forward::excerpt;
pub use service::{DelegationService, HaltCheck, ReconciledDelegation};
pub use types::{ChannelSink, DelegationOutcome, DelegationSink, DelegationSummary, Published};

/// Longest excerpt of a child message or failure reason that leaves the child session, in characters.
pub const MAX_EXCERPT_CHARS: usize = 240;
