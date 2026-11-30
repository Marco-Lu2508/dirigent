//! Events a session emits to its consumer.

use dirigent_types::SessionEventKind;

/// Something that happened in an agent session.
// `Update` carries a SessionEventKind by value (about 350 bytes since P1-C0); events move through channels one at a
// time, and boxing would change the public variant type.
#[allow(clippy::large_enum_variant)]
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
