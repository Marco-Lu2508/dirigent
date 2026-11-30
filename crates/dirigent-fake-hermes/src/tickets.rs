//! Single-use gateway tickets with a 30 second lifetime, as the real `hermes gateway tickets` issues them.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Lifetime of a ticket, in seconds, as reported in `expires_in`.
pub const TICKET_TTL_SECS: u64 = 30;

/// Purposes a ticket can be minted for (ref §3.2).
pub const PURPOSES: [&str; 4] =
    ["native-http", "native-profile-create", "native-profile-registry", "interactive"];

/// Set of issued tickets. A ticket is removed the first time it is redeemed.
#[derive(Debug, Default)]
pub struct TicketStore {
    issued: Mutex<HashMap<String, (String, Instant)>>,
}

impl TicketStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mints a ticket for `purpose`. Returns `None` for an unknown purpose.
    ///
    /// The returned value is a secret: callers must not log it.
    #[must_use]
    pub fn mint(&self, purpose: &str) -> Option<String> {
        if !PURPOSES.contains(&purpose) {
            return None;
        }
        let ticket = format!("tkt-{}", uuid::Uuid::new_v4().simple());
        let expires = Instant::now() + Duration::from_secs(TICKET_TTL_SECS);
        if let Ok(mut issued) = self.issued.lock() {
            issued.retain(|_, (_, deadline)| *deadline > Instant::now());
            issued.insert(ticket.clone(), (purpose.to_owned(), expires));
        }
        Some(ticket)
    }

    /// Redeems a ticket for `purpose`. A ticket is consumed even when the purpose does not match.
    #[must_use]
    pub fn redeem(&self, ticket: &str, purpose: &str) -> bool {
        let Ok(mut issued) = self.issued.lock() else {
            return false;
        };
        match issued.remove(ticket) {
            Some((granted, deadline)) => granted == purpose && deadline > Instant::now(),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_is_single_use_and_purpose_bound() {
        let store = TicketStore::new();
        let ticket = store.mint("native-http").expect("known purpose");
        assert!(!store.redeem(&ticket, "interactive"), "wrong purpose must fail");
        assert!(!store.redeem(&ticket, "native-http"), "a consumed ticket must not redeem again");
    }

    #[test]
    fn unknown_purpose_is_refused() {
        assert!(TicketStore::new().mint("root").is_none());
    }
}
