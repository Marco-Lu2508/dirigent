// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Folds a conversation's turns into a transcript and counts its messages, in one pass. Ported from Codeg's
//! `build_turns` and `decode_step` (cursor.rs 925-1148, 1337-1480), reduced to the transcript model: user prompts,
//! assistant text, reasoning, `!` shell turns (a user line and a shell call) and the tool calls of `tools.rs`.
//!
//! Every read goes through a [`Guard`]. A blob id is folded at most once per conversation, so a repeated id adds
//! nothing; a blob that is missing or is not well-formed protobuf is skipped and counted in `skipped_lines`; and at
//! most [`MAX_BLOBS`] blobs are read. The graph is two levels deep (turn, then its prompt and steps) and nothing
//! follows a blob's own references, so there is no recursion to bound: the guard stops a repeated id from folding
//! its items twice, and the budget caps the total reads for a hostile store.
//!
//! Not ported: the turn-timing journal. Codeg reads its own file written by its ACP connection layer (cursor.rs
//! 1140-1260), not Cursor data, and the transcript model carries no turn durations. The read-write fallback Codeg
//! uses for a store that will not open read-only is not ported: the plan forbids writes to another agent's store, and
//! `sqlite::open_read_only` already retries with `immutable=1` for read-only mounts.

use std::collections::HashSet;

use dirigent_types::{
    MessageId, SessionEventKind, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolContent,
    Transcript, TranscriptItem,
};

use super::state::State;
use super::store::Store;
use super::tools;
use crate::proto::{Reader, Value, all_bytes, first_bytes, first_str, first_varint};
use crate::text::{TOOL_OUTPUT_MAX_CHARS, truncate_chars};

/// The most blobs one conversation may read. Real conversations stay far below it; it bounds a hostile store.
pub(super) const MAX_BLOBS: usize = 100_000;

/// The fold of one conversation.
#[derive(Debug, Default)]
pub(super) struct Folded {
    /// The transcript, built only when collecting.
    pub(super) transcript: Transcript,
    /// User prompts and assistant text items, as the summary counts them.
    pub(super) message_count: u32,
    /// Text of the first prompt, for a title.
    pub(super) first_prompt: Option<String>,
    /// Blobs that were missing or not well-formed protobuf.
    pub(super) skipped: u32,
}

/// Which blob ids were read, so each is folded once, and how many were skipped as unreadable.
#[derive(Debug, Default)]
pub(super) struct Guard {
    seen: HashSet<Vec<u8>>,
    skipped: u32,
}

impl Guard {
    /// The data of blob `id`. `None` when the id was read before (not counted), past the read budget (not counted),
    /// missing, or not well-formed protobuf (counted as skipped).
    fn take(&mut self, store: &Store, id: &[u8]) -> Option<Vec<u8>> {
        if self.seen.len() >= MAX_BLOBS || !self.seen.insert(id.to_vec()) {
            return None;
        }
        match store.blob(id) {
            Some(data) if is_well_formed(&data) => Some(data),
            _ => {
                self.skipped = self.skipped.saturating_add(1);
                None
            }
        }
    }
}

/// Folds every turn of `state`. With `collect == false` only the counts are kept.
pub(super) fn fold(store: &Store, state: &State, collect: bool) -> Folded {
    let mut out = Folded::default();
    let mut guard = Guard::default();
    for (turn, turn_id) in state.turns.iter().enumerate() {
        let Some(blob) = guard.take(store, turn_id) else { continue };
        let mut fold = Fold { store, guard: &mut guard, collect, turn, out: &mut out };
        if let Some(agent_turn) = first_bytes(&blob, 1) {
            fold.agent_turn(agent_turn);
        } else if let Some(shell_turn) = first_bytes(&blob, 2) {
            fold.shell_turn(shell_turn);
        }
    }
    out.skipped = guard.skipped;
    out
}

/// Whether `buf` decodes as protobuf to its exact end without a malformed field.
fn is_well_formed(buf: &[u8]) -> bool {
    Reader::new(buf).all(|field| field.is_ok())
}

/// The state of one fold: where the events go and which turn is folded.
struct Fold<'a> {
    store: &'a Store,
    guard: &'a mut Guard,
    collect: bool,
    turn: usize,
    out: &'a mut Folded,
}

impl Fold<'_> {
    fn emit(&mut self, event: &SessionEventKind) {
        if self.collect {
            self.out.transcript.apply(event);
        }
    }

    /// An agent turn: its prompt (field 1), then its steps (field 2 holds blob ids).
    fn agent_turn(&mut self, agent_turn: &[u8]) {
        self.prompt(agent_turn);
        for (index, step_id) in all_bytes(agent_turn, 2).enumerate() {
            if let Some(step) = self.guard.take(self.store, step_id) {
                self.step(index, &step);
            }
        }
    }

    /// The turn's user prompt: its text field, when non-blank.
    fn prompt(&mut self, agent_turn: &[u8]) {
        let Some(id) = first_bytes(agent_turn, 1) else { return };
        let Some(message) = self.guard.take(self.store, id) else { return };
        let Some(text) = first_str(&message, 1).filter(|text| !text.trim().is_empty()) else { return };
        if self.out.first_prompt.is_none() {
            self.out.first_prompt = Some(text.to_owned());
        }
        self.out.message_count += 1;
        let id = MessageId::new(format!("cursor-turn-{}-user", self.turn));
        self.emit(&SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id,
            text: text.to_owned(),
            attachments: Vec::new(),
        }));
    }

    /// A `!` shell turn: the typed command (field 1 blob) and its output (field 2 blob). Shown as a user line
    /// `! <command>` and a shell call that completes with the output.
    fn shell_turn(&mut self, shell_turn: &[u8]) {
        let command = first_bytes(shell_turn, 1)
            .and_then(|id| self.guard.take(self.store, id))
            .and_then(|msg| first_str(&msg, 1).map(str::to_owned))
            .unwrap_or_default();
        if command.trim().is_empty() {
            return;
        }
        self.out.message_count += 1;
        let user = MessageId::new(format!("cursor-turn-{}-user", self.turn));
        self.emit(&SessionEventKind::ItemAdded(TranscriptItem::UserMessage {
            id: user,
            text: format!("! {command}"),
            attachments: Vec::new(),
        }));
        let id = format!("cursor-shell-{}", self.turn);
        let output = first_bytes(shell_turn, 2).and_then(|id| self.guard.take(self.store, id));
        let call = ToolCall {
            id: ToolCallId::new(id.clone()),
            title: command.clone(),
            kind: dirigent_types::ToolKind::Execute,
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: Vec::new(),
            raw_input: Some(serde_json::json!({ "command": command })),
        };
        self.emit(&SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
        if let Some(output) = output {
            let (text, code) = shell_output(&output);
            let mut update = ToolCallUpdate::new(ToolCallId::new(id));
            update.status = Some(if code == 0 { ToolCallStatus::Completed } else { ToolCallStatus::Failed });
            update.content = text.map(|text| vec![ToolContent::Text { text }]);
            self.emit(&SessionEventKind::ToolCallUpdated(update));
        }
    }

    /// One step: assistant text (field 1), a tool call (field 2) or reasoning (field 3).
    fn step(&mut self, index: usize, step: &[u8]) {
        for (number, body) in body_fields(step) {
            match number {
                1 => self.text(index, body),
                2 => self.tool(index, body),
                3 => self.thought(index, body),
                _ => {}
            }
        }
    }

    fn text(&mut self, index: usize, body: &[u8]) {
        let Some(text) = first_str(body, 1).filter(|text| !text.trim().is_empty()) else { return };
        self.out.message_count += 1;
        let id = MessageId::new(format!("cursor-turn-{}-step-{index}-text", self.turn));
        self.emit(&SessionEventKind::AgentMessageChunk { id, text: text.to_owned() });
    }

    fn thought(&mut self, index: usize, body: &[u8]) {
        let Some(text) = first_str(body, 1).filter(|text| !text.trim().is_empty()) else { return };
        let id = MessageId::new(format!("cursor-turn-{}-step-{index}-thought", self.turn));
        self.emit(&SessionEventKind::ThoughtChunk { id, text: text.to_owned() });
    }

    /// A tool call: `57` is its id; the one variant field holds `args` (1) and `result` (2).
    fn tool(&mut self, index: usize, body: &[u8]) {
        let id = first_str(body, 57)
            .filter(|id| !id.is_empty())
            .map_or_else(|| format!("cursor-tool-{}-{index}", self.turn), str::to_owned);
        let Some((number, payload)) = body_fields(body).find(|(number, _)| tools::name(*number).is_some())
        else {
            return;
        };
        let described = tools::describe(number, first_bytes(payload, 1));
        let call = ToolCall {
            id: ToolCallId::new(id.clone()),
            title: described.title,
            kind: described.kind,
            status: ToolCallStatus::Pending,
            content: Vec::new(),
            locations: described.locations,
            raw_input: described.raw_input,
        };
        self.emit(&SessionEventKind::ItemAdded(TranscriptItem::ToolCall(call)));
        if let Some(result) = first_bytes(payload, 2) {
            let (status, output) = tools::result(number, result);
            let mut update = ToolCallUpdate::new(ToolCallId::new(id));
            update.status = Some(status);
            update.content = output
                .map(|text| vec![ToolContent::Text { text: truncate_chars(&text, TOOL_OUTPUT_MAX_CHARS) }]);
            self.emit(&SessionEventKind::ToolCallUpdated(update));
        }
    }
}

/// The output text of a shell turn's result message and its exit code.
fn shell_output(msg: &[u8]) -> (Option<String>, i64) {
    let stdout = first_str(msg, 1).unwrap_or_default();
    let stderr = first_str(msg, 2).unwrap_or_default();
    let code = first_varint(msg, 3).unwrap_or(0);
    (tools::join_streams(stdout, stderr), i64::try_from(code).unwrap_or(i64::MAX))
}

/// The length-delimited fields of a message, in order; malformed input ends the list.
fn body_fields(buf: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    Reader::new(buf).map_while(Result::ok).filter_map(|(number, value)| match value {
        Value::Bytes(bytes) => Some((number, bytes)),
        _ => None,
    })
}
