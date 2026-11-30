//! Folds ACP `compaction_update` and `compaction_summary_chunk` updates into `Compaction` transcript items.

use std::collections::HashMap;

use agent_client_protocol::schema::MaybeUndefined;
use agent_client_protocol::v1::schema::{
    CompactionStatus as AcpStatus, CompactionSummaryChunk, CompactionUpdate, ContentBlock,
};
use dirigent_types::{Compaction, CompactionStatus, SessionEventKind, TranscriptItem};

/// What the mapper knows about one compaction.
#[derive(Debug)]
struct Entry {
    status: CompactionStatus,
    summary: String,
    error: Option<String>,
    /// The latest state was not sent as an event yet (a chunk arrived after the last update).
    dirty: bool,
}

/// Tracks the compactions of a session, by the agent's id, in order of first sight.
#[derive(Debug, Default)]
pub(crate) struct Compactions {
    entries: HashMap<String, Entry>,
    order: Vec<String>,
}

impl Compactions {
    fn entry(&mut self, id: &str) -> &mut Entry {
        if !self.entries.contains_key(id) {
            self.order.push(id.to_owned());
        }
        self.entries.entry(id.to_owned()).or_insert(Entry {
            status: CompactionStatus::InProgress,
            summary: String::new(),
            error: None,
            dirty: false,
        })
    }

    /// One `compaction_update`: patches the stored state and emits exactly one item.
    pub(crate) fn update(&mut self, update: CompactionUpdate) -> Vec<SessionEventKind> {
        let id = update.compaction_id.0.to_string();
        let entry = self.entry(&id);
        entry.status = status(&update.status);
        match update.summary {
            MaybeUndefined::Value(blocks) => entry.summary = blocks.iter().filter_map(text_of).collect(),
            MaybeUndefined::Null => entry.summary.clear(),
            MaybeUndefined::Undefined => {}
        }
        match update.error {
            MaybeUndefined::Value(error) => entry.error = Some(error),
            MaybeUndefined::Null => entry.error = None,
            MaybeUndefined::Undefined => {}
        }
        entry.dirty = false;
        vec![item(&id, entry)]
    }

    /// One `compaction_summary_chunk`: appends text; nothing is emitted until an update or the turn end.
    pub(crate) fn chunk(&mut self, chunk: &CompactionSummaryChunk) {
        let id = chunk.compaction_id.0.to_string();
        let entry = self.entry(&id);
        if let Some(text) = text_of(&chunk.content) {
            entry.summary.push_str(text);
        }
        entry.dirty = true;
    }

    /// Emits the compactions that changed since their last item (those that only received chunks). A compaction
    /// that is still `InProgress` when the turn ends has delivered its summary through chunks only, so it is
    /// reported `Completed`. Finished compactions are forgotten.
    pub(crate) fn flush(&mut self) -> Vec<SessionEventKind> {
        let mut events = Vec::new();
        for id in &self.order {
            if let Some(entry) = self.entries.get_mut(id)
                && entry.dirty
            {
                if entry.status == CompactionStatus::InProgress {
                    entry.status = CompactionStatus::Completed;
                }
                entry.dirty = false;
                events.push(item(id, entry));
            }
        }
        self.entries.retain(|_, entry| entry.status == CompactionStatus::InProgress);
        let entries = &self.entries;
        self.order.retain(|id| entries.contains_key(id));
        events
    }
}

fn item(id: &str, entry: &Entry) -> SessionEventKind {
    let mut compaction = Compaction::new(id, entry.status);
    if !entry.summary.is_empty() {
        compaction.summary = Some(entry.summary.clone());
    }
    compaction.error.clone_from(&entry.error);
    SessionEventKind::ItemAdded(TranscriptItem::Compaction(compaction))
}

/// Unknown statuses count as in progress.
fn status(status: &AcpStatus) -> CompactionStatus {
    match status {
        AcpStatus::Completed => CompactionStatus::Completed,
        AcpStatus::Failed => CompactionStatus::Failed,
        AcpStatus::Cancelled => CompactionStatus::Cancelled,
        _ => CompactionStatus::InProgress,
    }
}

fn text_of(block: &ContentBlock) -> Option<&str> {
    match block {
        ContentBlock::Text(text) => Some(&text.text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use agent_client_protocol::v1::schema::TextContent;

    use super::*;

    fn text(s: &str) -> ContentBlock {
        ContentBlock::Text(TextContent::new(s))
    }

    fn compaction(event: &SessionEventKind) -> &Compaction {
        match event {
            SessionEventKind::ItemAdded(TranscriptItem::Compaction(c)) => c,
            other => panic!("not a compaction: {other:?}"),
        }
    }

    /// Test 5: chunks alone give one item at the turn end, with the concatenated text.
    #[test]
    fn chunk_only_compaction_flushes_one_item_at_turn_end() {
        let mut state = Compactions::default();
        state.chunk(&CompactionSummaryChunk::new("k1", text("Hello ")));
        state.chunk(&CompactionSummaryChunk::new("k1", text("world")));
        state.chunk(&CompactionSummaryChunk::new("k2", text("other")));
        let events = state.flush();
        assert_eq!(events.len(), 2);
        assert_eq!(compaction(&events[0]).summary.as_deref(), Some("Hello world"));
        assert_eq!(compaction(&events[0]).status, CompactionStatus::Completed);
        assert_eq!(compaction(&events[1]).summary.as_deref(), Some("other"));
        assert!(state.flush().is_empty(), "flushed once");
    }

    /// Chunks before a final update without summary keep the text; each update emits one item; unknown statuses
    /// are in progress; a null summary clears.
    #[test]
    fn updates_emit_one_item_each_and_patch_semantics_hold() {
        let mut state = Compactions::default();
        state.chunk(&CompactionSummaryChunk::new("c", text("abc")));
        let odd = CompactionUpdate::new("c", AcpStatus::Other("paused".into()));
        let events = state.update(odd);
        assert_eq!(events.len(), 1);
        assert_eq!(compaction(&events[0]).status, CompactionStatus::InProgress);
        assert_eq!(compaction(&events[0]).summary.as_deref(), Some("abc"));
        assert!(state.flush().is_empty(), "the update already carried the chunk");
        let done = state.update(CompactionUpdate::new("c", AcpStatus::Completed));
        assert_eq!(compaction(&done[0]).summary.as_deref(), Some("abc"));
        let cleared =
            state.update(CompactionUpdate::new("c", AcpStatus::Completed).summary(MaybeUndefined::Null));
        assert_eq!(compaction(&cleared[0]).summary, None);
    }
}
