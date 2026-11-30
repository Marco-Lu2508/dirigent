//! Messages on the event WebSocket ([`crate::routes::EVENTS`]). Text frames, one JSON object each.

use dirigent_types::SessionEvent;
use serde::{Deserialize, Serialize};

/// Server to client.
// Event carries a SessionEvent by value; boxing it would change the public field type.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    /// First message after the upgrade.
    Hello {
        /// [`crate::PROTOCOL_VERSION`] of the server.
        protocol_version: u32,
        /// Sequence number of the latest event; the next event has `server_seq + 1`.
        server_seq: u64,
    },
    /// One event. Sequence numbers increase by one without gaps.
    Event {
        /// Sequence number.
        seq: u64,
        /// The event.
        event: SessionEvent,
    },
    /// The requested resume point is no longer buffered: reload state through the commands, then continue
    /// from `server_seq`.
    Resync {
        /// Sequence number to continue from.
        server_seq: u64,
    },
    /// Answer to [`ClientMessage::Ping`].
    Pong,
}

/// Client to server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Send every event after `since`. Sent once after [`ServerMessage::Hello`]; without it the server streams
    /// only new events.
    Resume {
        /// Last sequence number the client applied.
        since: u64,
    },
    /// Keep-alive.
    Ping,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{SessionEventKind, SessionId};

    #[test]
    fn messages_round_trip() {
        let msg = ServerMessage::Event {
            seq: 7,
            event: SessionEvent { session_id: SessionId::new("s"), kind: SessionEventKind::Closed },
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert!(json.starts_with(r#"{"type":"event","seq":7"#));
        assert_eq!(serde_json::from_str::<ServerMessage>(&json).unwrap(), msg);
        let resume: ClientMessage = serde_json::from_str(r#"{"type":"resume","since":3}"#).unwrap();
        assert_eq!(resume, ClientMessage::Resume { since: 3 });
    }
}
