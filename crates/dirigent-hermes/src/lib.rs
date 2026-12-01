//! Hermes instances for Dirigent: how the Hermes CLI is run locally, over SSH or in a container, how profiles are
//! found, how the gateway is attached, and how tickets and the SSH tunnel are obtained, plus the clients of the
//! gateway (WebSocket JSON-RPC and native HTTP) tied together by [`HermesInstance`]. Conversations run through
//! `dirigent-acp` over the viewer command; this crate covers everything around them.

mod attach;
mod config;
mod error;
#[cfg(feature = "test-seams")]
pub mod exchange_tap;
pub mod gateway;
pub mod history;
mod instance;
mod native_http;
mod profiles;
mod ticket;
mod tickets;
mod transport;
mod tunnel;
mod viewer;

pub use attach::{AttachVerdict, attach};
pub use config::{HermesInstanceConfig, ProfileFilter, SshTarget, Transport};
pub use error::HermesError;
pub use gateway::{GatewayClient, GatewayEvent, GatewayOptions, ReconnectPolicy, RpcError};
pub use instance::HermesInstance;
pub use native_http::{NativeHttp, TicketProvider};
pub use profiles::{ProfileInfo, scan_profiles};
/// The HTTP method type of [`NativeHttp::send`], so drivers can name it without depending on `reqwest`.
pub use reqwest::Method;
pub use ticket::Ticket;
pub use tickets::{TicketPurpose, TicketSource};
pub use transport::{hermes_command, ssh_options};
pub use tunnel::{Tunnel, forward_args};
pub use viewer::viewer_command;
