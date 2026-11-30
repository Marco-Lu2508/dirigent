//! Single-use gateway tickets. The value is secret: `Debug` never prints it and nothing logs it.

use std::fmt;

/// A single-use gateway ticket (30 s TTL). Clone-free on purpose: a ticket is spent once.
pub struct Ticket(String);

impl Ticket {
    /// Wraps a ticket value received from Hermes.
    #[must_use]
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The ticket value, for the one request it is minted for. Never log the result.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket(<redacted>)")
    }
}
