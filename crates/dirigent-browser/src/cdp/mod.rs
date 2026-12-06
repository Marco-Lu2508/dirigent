//! `DevTools` connection (P4 PB1): the WebSocket client, frame decoding and per-target sessions.

pub mod client;
pub mod frames;
pub mod session;

pub use client::CdpClient;
pub use frames::CdpEvent;
pub use session::{SessionEvents, SessionHandle};
