//! Support for the Prime Agent daemon protocol.
//!
//! It holds the protocol constants, the wire types, the endpoint handling and the daemon client. Dirigent mirrors the wire types instead of linking Prime's
//! crates; see `docs/plans/P1-prime.md`.

pub mod client;
pub mod endpoint;
pub mod map;
pub mod wire;

pub use client::{AgentFrame, ClientError, ClientOptions, ConnState, PeerCheck, PrimeClient, SessionFrame};
pub use endpoint::{Endpoint, SpawnPolicy};

/// Protocol name that a `daemon_hello` must carry.
pub const DAEMON_PROTOCOL_NAME: &str = "prime-agent.daemon";

/// Protocol version that Dirigent accepts. Any other version is refused.
pub const DAEMON_PROTOCOL_VERSION: u32 = 7;

/// Prime Agent release whose behaviour the recorded fixtures pin.
pub const PINNED_PRIME_VERSION: &str = "0.10.5";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_constants_match_the_protocol_document() {
        assert_eq!(DAEMON_PROTOCOL_NAME, "prime-agent.daemon");
        assert_eq!(DAEMON_PROTOCOL_VERSION, 7);
        assert_eq!(PINNED_PRIME_VERSION, "0.10.5");
    }
}
