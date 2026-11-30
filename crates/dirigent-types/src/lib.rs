//! Shared domain types for Dirigent.
//!
//! The server, the browser UI and the CLI all speak in these types. The crate depends on serde only, so it
//! compiles for the server and for WebAssembly alike. [`transcript::Transcript::apply`] is the single reducer
//! that turns [`event::SessionEventKind`] values into a transcript; server and UI both use it, so they can never
//! disagree about what a session contains.

pub mod agent;
pub mod event;
pub mod ids;
pub mod session;
pub mod transcript;

pub use agent::{AgentCapabilities, AgentInfo, AgentProtocol};
pub use event::{SessionEvent, SessionEventKind, ToolCallUpdate};
pub use ids::{AgentId, MessageId, PermissionRequestId, SessionId, ToolCallId};
pub use session::{SessionInfo, SessionState, StopReason};
pub use transcript::{
    NoticeLevel, PermissionOption, PermissionOptionKind, PermissionRequest, PermissionResolution, PlanEntry,
    PlanEntryPriority, PlanEntryStatus, ToolCall, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    Transcript, TranscriptItem,
};
