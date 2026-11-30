//! The tantivy schema of the history index, the session hash and the on-disk version marker.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tantivy::schema::{
    Field, IndexRecordOption, NumericOptions, STORED, STRING, Schema, TEXT, TextFieldIndexing, TextOptions,
};

use crate::error::HistoryError;

/// Version of the index layout. A directory written with another version is recreated by
/// [`crate::HistoryIndex::open`]; bump it with every change of the schema or of what [`super::turn_chunks`]
/// puts into a document.
pub const SCHEMA_VERSION: u32 = 2;

/// `item` value of a session's title document; turn documents store their first item's index plus one.
pub(super) const TITLE_ITEM: u64 = 0;

/// File in the index directory that records which layout and which incarnation of the index it holds.
pub(super) const MARKER_FILE: &str = "dirigent-index.json";

/// The fields of the schema, resolved once.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fields {
    /// `agent_id:native_id`, stored; `delete_term` on it replaces a whole session.
    pub key: Field,
    /// FNV-1a of the key as a fast field: hits collapse per session without reading stored documents.
    pub session: Field,
    /// The agent id, for the agent filter.
    pub agent: Field,
    /// The project directory and every ancestor of it, for the project filter.
    pub project: Field,
    /// Every model the session used, for the model filter.
    pub model: Field,
    /// The session's last activity: date filter and stored copy.
    pub updated_ms: Field,
    /// Title document: [`TITLE_ITEM`]; turn document: index of the turn's first transcript item plus one.
    pub item: Field,
    /// The session title (title documents only).
    pub title: Field,
    /// The text of one turn (turn documents only).
    pub text: Field,
    /// The pairs of adjacent words of the text (turn documents only; see `shingle`), not stored.
    pub pairs: Field,
}

/// Builds the schema and resolves its fields.
pub(super) fn build() -> (Schema, Fields) {
    let mut builder = Schema::builder();
    let fast_indexed = NumericOptions::default().set_indexed().set_fast();
    let key = builder.add_text_field("key", STRING | STORED);
    let session = builder.add_u64_field("session", fast_indexed.clone());
    let agent = builder.add_text_field("agent", STRING);
    let project = builder.add_text_field("project", STRING);
    let model = builder.add_text_field("model", STRING);
    let updated_ms = builder.add_i64_field("updated_ms", fast_indexed.set_stored());
    let item = builder.add_u64_field("item", NumericOptions::default().set_fast().set_stored());
    // `TEXT` is the default tokenizer with frequencies and positions (phrases need them).
    let title = builder.add_text_field("title", TEXT | STORED);
    let text = builder.add_text_field("text", TEXT | STORED);
    // Pairs come pre-tokenised; they need positions so that phrases of more than two words can be matched.
    let pairs = builder.add_text_field(
        "pairs",
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default().set_index_option(IndexRecordOption::WithFreqsAndPositions),
        ),
    );
    let fields = Fields { key, session, agent, project, model, updated_ms, item, title, text, pairs };
    (builder.build(), fields)
}

/// FNV-1a, 64 bit, of a session key: the value of the `session` fast field.
#[must_use]
pub(super) fn session_hash(key: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// What the marker file records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Marker {
    /// The [`SCHEMA_VERSION`] the directory was created with.
    pub schema_version: u32,
    /// Identifies this incarnation of the index; a catalog compares it to know what its stamps describe.
    pub id: String,
}

impl Marker {
    /// A marker for a new index with a fresh id.
    pub fn fresh(schema_version: u32) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        Self { schema_version, id: format!("{nanos:x}-{:x}-{count:x}", std::process::id()) }
    }

    /// The marker in `dir`, if it exists and is readable.
    pub fn read(dir: &Path) -> Option<Self> {
        let bytes = std::fs::read(dir.join(MARKER_FILE)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Writes the marker into `dir`.
    pub fn write(&self, dir: &Path) -> Result<(), HistoryError> {
        let path = dir.join(MARKER_FILE);
        let bytes = serde_json::to_vec(self).map_err(|err| super::index_error(dir, err))?;
        std::fs::write(&path, bytes).map_err(|err| HistoryError::io(path, err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_fnv1a_and_stable() {
        assert_eq!(session_hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(session_hash("a"), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(session_hash("claude-code:x"), session_hash("claude-code:y"));
    }

    #[test]
    fn fresh_markers_differ_and_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (Marker::fresh(SCHEMA_VERSION), Marker::fresh(SCHEMA_VERSION));
        assert_ne!(one.id, two.id);
        assert!(Marker::read(dir.path()).is_none());
        one.write(dir.path()).unwrap();
        assert_eq!(Marker::read(dir.path()), Some(one));
    }
}
