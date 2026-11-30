//! Shared helpers for the row tests.
#![allow(dead_code)]

use dirigent_prime::map::{MapState, map_event};
use dirigent_prime::wire::parse_event;
use dirigent_types::{NoticeLevel, SessionEventKind, TranscriptItem};
use serde_json::{Value, json};

/// Session id used by every row test; ids read `prime:s:...`.
pub const SID: &str = "s";

pub fn st() -> MapState {
    MapState::new(SID)
}

/// Feeds one raw wire event (JSON) to the mapper.
pub fn run(state: &mut MapState, event: &Value) -> Vec<SessionEventKind> {
    map_event(state, &parse_event(event))
}

/// An assistant message with `content` and a timestamp.
pub fn asst(content: &Value, ts: i64) -> Value {
    json!({"role": "assistant", "content": content, "timestamp": ts})
}

pub fn text_block(text: &str) -> Value {
    json!([{"type": "text", "text": text}])
}

pub fn msg(kind: &str, message: &Value) -> Value {
    json!({"type": kind, "message": message})
}

/// A `message_update` of an assistant message carrying `content`.
pub fn update(content: &Value) -> Value {
    msg("message_update", &asst(content, 1))
}

pub fn user(text: &str, ts: i64) -> Value {
    json!({"role": "user", "content": text, "timestamp": ts})
}

/// The `Notice` items among `events`, with their level.
pub fn notices(events: &[SessionEventKind]) -> Vec<(NoticeLevel, String)> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text }) => {
                Some((*level, text.clone()))
            }
            _ => None,
        })
        .collect()
}
