//! The API between the Dirigent server and its clients (browser UI, CLI).
//!
//! - **Commands** are `POST` requests with a JSON body to the paths in [`routes`]. Every state-changing request
//!   carries the CSRF token from [`api::BootstrapResponse`] in the [`CSRF_HEADER`] header.
//! - **Events** flow over one WebSocket at [`routes::EVENTS`]. The server first sends [`ws::ServerMessage::Hello`]
//!   with its current sequence number, then [`ws::ServerMessage::Event`]s in order. A client that reconnects sends
//!   [`ws::ClientMessage::Resume`] with the last sequence it applied; the server replays what it still buffers or
//!   answers [`ws::ServerMessage::Resync`], after which the client reloads state through the commands.

pub mod api;
pub mod routes;
pub mod ws;

/// Version of this protocol. The server rejects clients with a different major version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Header that carries the CSRF token on state-changing requests.
pub const CSRF_HEADER: &str = "x-dirigent-csrf";

/// Name of the `HttpOnly` session cookie set by [`routes::PAIR`].
pub const SESSION_COOKIE: &str = "dirigent_session";
