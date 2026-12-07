//! The realtime companion relay (P5 PFM5): what the server relays between the browser and a realtime provider.
//!
//! The wire loop itself lives in the server (it owns the WebSocket); this module holds everything that can be tested
//! without one: the provider seam ([`relay::RealtimeProvider`]) with the scripted [`fake::FakeProvider`], the session
//! limits and start check ([`session`]), and the closed set of companion tools with their confirmation gate
//! ([`tools`], [`relay::Confirmations`]).
//!
//! No real provider is implemented here. The wire protocol of a vendor goes behind [`relay::RealtimeProvider`]; until
//! one exists the server answers `409 not_configured`.

pub mod fake;
pub mod relay;
pub mod session;
pub mod tools;

pub use relay::{
    Answer, Confirmations, ProviderEvent, ProviderLink, ProviderRx, ProviderTx, RealtimeProvider,
};
pub use session::{
    EndReason, Limits, MAX_AUDIO_FRAME_BYTES, MAX_PENDING_CALLS, QUEUE_FRAMES, SessionParams, StartError,
    Wake, check_start, next_wake,
};
pub use tools::{Tool, ToolError, ToolHost};
