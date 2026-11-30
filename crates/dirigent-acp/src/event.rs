//! Events a session emits to its consumer.

use dirigent_types::SessionEventKind;

/// Something that happened in an agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpEvent {
    /// A translated update, see the mapping in the crate documentation.
    Update(SessionEventKind),
    /// The agent process exited or the connection broke. No further events follow.
    Exited {
        /// Human-readable cause, for display and logs.
        reason: String,
    },
}
