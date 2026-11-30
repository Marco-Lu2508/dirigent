//! Mirror of the Prime Agent daemon wire protocol (protocol 7, tested against release 0.10.5).
//!
//! The types here are hand-written mirrors, not links to Prime's crates. Every payload is tolerant: unknown
//! fields are ignored or kept as raw JSON, and unknown frame or event types become `Other` with the raw value
//! retained, so a newer daemon cannot break parsing of frames Dirigent already understands.

pub mod command;
pub mod event;
pub mod inbound;
pub mod message;
pub mod payload;
pub mod snapshot;

pub use command::{Command, envelope};
pub use event::{EventWire, parse_event};
pub use inbound::{Inbound, parse_line};
pub use message::{BlockWire, ContentWire, MessageWire, Role, decode_messages};
pub use payload::{
    AutonomyGatesWire, AutonomyLimitsWire, AutonomyStatusWire, ChildRowWire, CompactionEndWire,
    ConnectionStateWire, CronJobWire, ErrorCode, ErrorInfo, EventMeta, GoalWire, Hello, RefinementResultWire,
    ReplayInfo, ResumeCursor, RosterEntryWire, SavedSessionWire, SummaryWire, limit,
};
pub use snapshot::{AttachData, SnapshotWire};

/// Protocol name that a `daemon_hello` must carry.
pub const PROTOCOL_NAME: &str = "prime-agent.daemon";

/// Protocol version that Dirigent speaks.
pub const PROTOCOL_VERSION: u32 = 7;

/// Schema revision of the Prime release that the recorded fixtures pin (0.10.5).
pub const TESTED_SCHEMA_REVISION: u32 = 30;

/// Errors from reading wire frames. Parsing never panics; every malformed input maps to one of these.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WireError {
    /// The line is not a JSON value.
    #[error("frame is not JSON: {0}")]
    NotJson(String),
    /// The JSON value is not the shape a known frame or message requires.
    #[error("malformed {what}: {reason}")]
    Malformed {
        /// Which wire structure failed.
        what: &'static str,
        /// Why it failed, in terms of the missing or mistyped field.
        reason: String,
    },
}
