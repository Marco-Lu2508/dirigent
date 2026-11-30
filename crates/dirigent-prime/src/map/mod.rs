//! Pure mapper from Prime daemon events to Dirigent session events (P1-PRT5).
//!
//! Nothing here does I/O. A [`MapState`] per session turns decoded wire events into `SessionEventKind`s. Ids are
//! deterministic, so mapping the same events twice gives the same output, and a re-attach does not duplicate items.
//! The rules are the table in `docs/plans/P1-prime-mapping.md`, sections 2 and 2.4.

use std::collections::{BTreeMap, VecDeque};

use dirigent_types::{MessageId, SessionEventKind, SessionState, TranscriptItem};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::wire::payload::ResumeCursor;
use crate::wire::{BlockWire, ContentWire, MessageWire};

mod agent;
mod attach;
mod events;
mod extras;
mod tools;

pub use agent::{AgentFrame, binding, map_agent_frame};
pub use attach::map_attach;
pub use events::map_event;
pub use extras::{REASONING_CONTROL_ID, refine_started, subagent_removed};

pub use crate::wire::SnapshotWire;

/// Largest bash output tail kept per run, in bytes. Same cap as the ACP adapter.
pub(crate) const OUTPUT_CAP: usize = 64 * 1024;

/// What the mapper remembers about one tool call from the assistant message that announced it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolEntry {
    /// Tool name, as Prime reports it.
    pub(crate) name: String,
    /// Arguments the model passed, raw.
    pub(crate) args: Value,
}

/// The assistant message being streamed.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct OpenMessage {
    /// Ordinal `n` of the message, so ids read `prime:<sid>:m<n>.<k>`.
    pub(crate) ordinal: u64,
    /// Text already emitted for each content block, indexed by block index `k`.
    pub(crate) emitted: Vec<String>,
}

/// Per-session mapping state. Create one per Prime session and keep it for the session's life.
#[derive(Debug, Clone)]
pub struct MapState {
    pub(crate) agent_session_id: String,
    pub(crate) generation: String,
    pub(crate) sequence: u64,
    /// Prompts we sent and have not yet seen echoed back, oldest first.
    pub(crate) own_prompts: VecDeque<String>,
    pub(crate) user_ordinal: u64,
    pub(crate) assistant_ordinal: u64,
    pub(crate) compaction_ordinal: u64,
    pub(crate) open: Option<OpenMessage>,
    pub(crate) tools: BTreeMap<String, ToolEntry>,
    pub(crate) running: bool,
    /// Stop reason of the last assistant message in the current turn.
    pub(crate) stop: Option<String>,
    /// The compaction in progress.
    pub(crate) compaction: Option<dirigent_types::CompactionId>,
    /// Run id of the user bash command in progress.
    pub(crate) bash: Option<String>,
    /// Tail of the bash output, capped at [`OUTPUT_CAP`].
    pub(crate) bash_tail: String,
    /// Timestamp (epoch ms) of the last message folded into the transcript.
    pub(crate) last_folded_ms: i64,
    /// Whether the drift warning has been logged for this session.
    pub(crate) drift_logged: bool,
    /// Summary text streamed by `compaction_summary_delta` since the compaction started.
    pub(crate) compaction_summary: String,
    /// Thinking levels the model offers, from the last snapshot.
    pub(crate) thinking_levels: Vec<String>,
}

/// The persisted part of a [`MapState`]. Serialised by [`MapState::cursor`].
#[derive(Debug, Serialize, Deserialize)]
struct CursorRepr {
    generation: String,
    sequence: u64,
    folded_ms: i64,
    assistant: u64,
    user: u64,
    compaction: u64,
}

impl MapState {
    /// A fresh state for the Prime session `agent_session_id`.
    #[must_use]
    pub fn new(agent_session_id: &str) -> Self {
        Self {
            agent_session_id: agent_session_id.to_owned(),
            generation: String::new(),
            sequence: 0,
            own_prompts: VecDeque::new(),
            user_ordinal: 0,
            assistant_ordinal: 0,
            compaction_ordinal: 0,
            open: None,
            tools: BTreeMap::new(),
            running: false,
            stop: None,
            compaction: None,
            bash: None,
            bash_tail: String::new(),
            last_folded_ms: 0,
            drift_logged: false,
            compaction_summary: String::new(),
            thinking_levels: Vec::new(),
        }
    }

    /// The position and id counters, as a string that [`MapState::from_cursor`] reads back.
    #[must_use]
    pub fn cursor(&self) -> String {
        let repr = CursorRepr {
            generation: self.generation.clone(),
            sequence: self.sequence,
            folded_ms: self.last_folded_ms,
            assistant: self.assistant_ordinal,
            user: self.user_ordinal,
            compaction: self.compaction_ordinal,
        };
        serde_json::to_string(&repr).unwrap_or_default()
    }

    /// Restores a state from [`MapState::cursor`]. An unreadable cursor gives a fresh state.
    #[must_use]
    pub fn from_cursor(agent_session_id: &str, cursor: &str) -> Self {
        let mut state = Self::new(agent_session_id);
        if let Ok(repr) = serde_json::from_str::<CursorRepr>(cursor) {
            state.generation = repr.generation;
            state.sequence = repr.sequence;
            state.last_folded_ms = repr.folded_ms;
            state.assistant_ordinal = repr.assistant;
            state.user_ordinal = repr.user;
            state.compaction_ordinal = repr.compaction;
        }
        state
    }

    /// Records the resume cursor that came with a live event or a re-attach.
    pub fn note_cursor(&mut self, cursor: &ResumeCursor) {
        self.generation.clone_from(&cursor.generation);
        self.sequence = cursor.sequence;
    }
}

/// Maps a prompt we just sent: the user message, and the session turns to `Running`.
pub fn own_prompt(state: &mut MapState, text: &str) -> Vec<SessionEventKind> {
    state.own_prompts.push_back(text.to_owned());
    state.user_ordinal += 1;
    state.running = true;
    vec![
        SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: MessageId::new(user_id(&state.agent_session_id, state.user_ordinal)),
            text: text.to_owned(),
            attachments: Vec::new(),
        }),
        SessionEventKind::StateChanged(SessionState::Running),
    ]
}

/// Deterministic id of the user message with ordinal `k`.
pub(crate) fn user_id(sid: &str, k: u64) -> String {
    format!("prime:{sid}:u{k}")
}

/// Deterministic id of content block `k` of assistant message `n`.
pub(crate) fn message_id(sid: &str, n: u64, k: usize) -> MessageId {
    MessageId::new(format!("prime:{sid}:m{n}.{k}"))
}

/// Deterministic id of the compaction with ordinal `k`.
pub(crate) fn compaction_id(sid: &str, k: u64) -> dirigent_types::CompactionId {
    dirigent_types::CompactionId::new(format!("prime:{sid}:c{k}"))
}

/// Opens the assistant message if none is open, and returns its ordinal.
pub(crate) fn open_message(state: &mut MapState) -> u64 {
    if let Some(open) = &state.open {
        return open.ordinal;
    }
    state.assistant_ordinal += 1;
    let ordinal = state.assistant_ordinal;
    state.open = Some(OpenMessage { ordinal, emitted: Vec::new() });
    ordinal
}

/// Folds a message's timestamp into the overlap cursor.
pub(crate) fn fold_timestamp(state: &mut MapState, timestamp: Option<i64>) {
    if let Some(t) = timestamp {
        state.last_folded_ms = state.last_folded_ms.max(t);
    }
}

/// The content blocks of a message, indexed by block index. Plain string content is block 0.
pub(crate) fn blocks_of(msg: &MessageWire) -> Vec<(usize, BlockWire)> {
    match &msg.content {
        ContentWire::Text(text) => vec![(0, BlockWire::Text(text.clone()))],
        ContentWire::Blocks(blocks) => blocks.iter().cloned().enumerate().collect(),
    }
}

/// The text of a message: its string content, or its text blocks joined.
pub(crate) fn text_of(msg: &MessageWire) -> String {
    match &msg.content {
        ContentWire::Text(text) => text.clone(),
        ContentWire::Blocks(blocks) => blocks
            .iter()
            .filter_map(|b| match b {
                BlockWire::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect(),
    }
}

/// Result of comparing the text already shown with the full text the agent now reports.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Diff {
    /// Nothing new.
    Same,
    /// The new suffix to append.
    Append(String),
    /// The full text no longer starts with what was shown.
    Drift,
}

/// Compares what was shown with the full text. Missed deltas show up as a longer full text.
pub(crate) fn diff_text(shown: &str, full: &str) -> Diff {
    if full == shown {
        return Diff::Same;
    }
    match full.strip_prefix(shown) {
        Some("") => Diff::Same,
        Some(rest) => Diff::Append(rest.to_owned()),
        None => Diff::Drift,
    }
}

/// Logs the drift warning once per session, and keeps what was already shown.
pub(crate) fn log_drift(state: &mut MapState) {
    if !state.drift_logged {
        state.drift_logged = true;
        eprintln!(
            "prime mapper: an assistant text changed outside its appended suffix; keeping the shown text"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_detects_suffix_same_and_drift() {
        assert_eq!(diff_text("ab", "abcd"), Diff::Append("cd".to_owned()));
        assert_eq!(diff_text("ab", "ab"), Diff::Same);
        assert_eq!(diff_text("", "x"), Diff::Append("x".to_owned()));
        assert_eq!(diff_text("ab", "xb"), Diff::Drift);
    }
}
