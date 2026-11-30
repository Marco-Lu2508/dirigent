//! Support for the Prime Agent daemon protocol.
//!
//! This is the P1-PT1 skeleton. It holds the protocol constants that every later part of the driver checks. The wire
//! types, endpoint and client arrive in later tasks. Dirigent mirrors the wire types instead of linking Prime's
//! crates; see `docs/plans/P1-prime.md`.

pub mod map;
pub mod wire;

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
