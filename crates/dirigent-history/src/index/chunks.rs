//! Turn documents: what of a transcript goes into the full-text index, in pieces a hit can jump to.

use dirigent_types::{ToolCall, ToolContent, Transcript, TranscriptItem};

/// Longest text of one turn document, in bytes. A turn is cut on a character boundary at this size.
pub const MAX_CHUNK_BYTES: usize = 32 * 1024;

/// One turn of a conversation as the index sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnChunk {
    /// Index of the turn's first item in the transcript: the user prompt that opened it, or `0` for text that
    /// comes before the first prompt. This is where a search hit jumps to.
    pub item_index: u32,
    /// The searchable text of the turn: the prompt, the agent's replies, the titles and file paths of its tool
    /// calls, one per line. Thoughts, plans, notices and tool output are not part of it.
    pub text: String,
}

/// Splits a transcript into turns: a turn starts at every user prompt and runs to the next one. Turns without
/// any searchable text are left out. Pure; no turn text exceeds [`MAX_CHUNK_BYTES`].
#[must_use]
pub fn turn_chunks(transcript: &Transcript) -> Vec<TurnChunk> {
    let mut chunks = Vec::new();
    let mut open = Open::new(0);
    for (index, item) in transcript.items.iter().enumerate() {
        // INVARIANT: a transcript with more than u32::MAX items is not realistic; the index saturates.
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        if let TranscriptItem::UserMessage { text, .. } = item {
            open.finish_into(&mut chunks);
            open = Open::new(index);
            open.push(text);
            continue;
        }
        match item {
            // Agent-written text: replies and notes (neither reply nor tool call) are both searchable.
            TranscriptItem::AgentMessage { text, .. } | TranscriptItem::AgentNote { text, .. } => {
                open.push(text);
            }
            TranscriptItem::ToolCall(call) => open.push_tool_call(call),
            TranscriptItem::Question(question) => open.push(&question.message),
            TranscriptItem::Compaction(compaction) => {
                if let Some(summary) = &compaction.summary {
                    open.push(summary);
                }
            }
            TranscriptItem::UserMessage { .. }
            | TranscriptItem::Thought { .. }
            | TranscriptItem::Plan { .. }
            | TranscriptItem::PermissionRequest(_)
            | TranscriptItem::TurnEnded { .. }
            | TranscriptItem::Notice { .. }
            | TranscriptItem::Unknown => {}
        }
    }
    open.finish_into(&mut chunks);
    chunks
}

/// The turn being collected.
struct Open {
    item_index: u32,
    text: String,
}

impl Open {
    fn new(item_index: u32) -> Self {
        Self { item_index, text: String::new() }
    }

    fn finish_into(self, chunks: &mut Vec<TurnChunk>) {
        if !self.text.is_empty() {
            chunks.push(TurnChunk { item_index: self.item_index, text: self.text });
        }
    }

    /// Appends `part` on a new line, cut so that the turn stays within [`MAX_CHUNK_BYTES`].
    fn push(&mut self, part: &str) {
        let part = part.trim();
        if part.is_empty() || self.text.len() >= MAX_CHUNK_BYTES {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
        }
        let room = MAX_CHUNK_BYTES.saturating_sub(self.text.len());
        let end = part.floor_char_boundary(room.min(part.len()));
        self.text.push_str(&part[..end]);
    }

    /// A tool call contributes its title and the paths it touched that the title does not already name.
    fn push_tool_call(&mut self, call: &ToolCall) {
        self.push(&call.title);
        let diff_paths = call.content.iter().filter_map(|content| match content {
            ToolContent::Diff { path, .. } => Some(path.as_str()),
            ToolContent::Text { .. } | ToolContent::Terminal { .. } => None,
        });
        let mut seen: Vec<&str> = Vec::new();
        for path in call.locations.iter().map(|location| location.path.as_str()).chain(diff_paths) {
            if !path.is_empty() && !call.title.contains(path) && !seen.contains(&path) {
                seen.push(path);
                self.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{
        MessageId, NoticeLevel, StopReason, ToolCallId, ToolCallStatus, ToolKind, ToolLocation,
    };

    use super::*;

    fn user(text: &str) -> TranscriptItem {
        TranscriptItem::UserMessage { id: MessageId::new("u"), text: text.into(), attachments: Vec::new() }
    }

    fn agent(text: &str) -> TranscriptItem {
        TranscriptItem::AgentMessage { id: MessageId::new("a"), text: text.into() }
    }

    fn tool(title: &str, paths: &[&str]) -> TranscriptItem {
        TranscriptItem::ToolCall(ToolCall {
            id: ToolCallId::new("t"),
            title: title.into(),
            kind: ToolKind::Read,
            status: ToolCallStatus::Completed,
            content: vec![ToolContent::Text { text: "never indexed output".into() }],
            locations: paths.iter().map(|path| ToolLocation { path: (*path).into(), line: None }).collect(),
            raw_input: None,
        })
    }

    #[test]
    fn turns_start_at_prompts_and_skip_everything_else() {
        let transcript = Transcript {
            items: vec![
                agent("before any prompt"),
                user("first"),
                TranscriptItem::Thought { id: MessageId::new("th"), text: "secret thoughts".into() },
                tool("Read a.rs", &["/p/a.rs", "/p/b.rs"]),
                tool("Read /p/c.rs", &["/p/c.rs"]),
                agent("answer"),
                TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn },
                TranscriptItem::Notice { level: NoticeLevel::Error, text: "boom".into() },
                user("   "),
                user("third"),
            ],
        };
        let chunks = turn_chunks(&transcript);
        let shown: Vec<(u32, &str)> = chunks.iter().map(|c| (c.item_index, c.text.as_str())).collect();
        assert_eq!(
            shown,
            [
                (0, "before any prompt"),
                // The paths a title already names are not repeated.
                (1, "first\nRead a.rs\n/p/a.rs\n/p/b.rs\nRead /p/c.rs\nanswer"),
                (9, "third"),
            ]
        );
        let none = turn_chunks(&Transcript::new());
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn a_long_turn_is_cut_on_a_character_boundary() {
        // 'é' takes two bytes, so 32 KiB is hit in the middle of a character when the text starts with one byte.
        let transcript = Transcript { items: vec![user(&format!("x{}", "é".repeat(MAX_CHUNK_BYTES)))] };
        let chunks = turn_chunks(&transcript);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].text.len() <= MAX_CHUNK_BYTES);
        assert!(chunks[0].text.len() >= MAX_CHUNK_BYTES - 1, "{}", chunks[0].text.len());
        assert!(chunks[0].text.starts_with("xé") && chunks[0].text.ends_with('é'));
    }

    #[test]
    fn later_parts_of_a_full_turn_are_dropped() {
        let long = "w ".repeat(MAX_CHUNK_BYTES);
        let transcript = Transcript { items: vec![user(&long), agent("never fits")] };
        let chunks = turn_chunks(&transcript);
        assert_eq!(chunks.len(), 1);
        assert!(!chunks[0].text.contains("never fits"));
    }
}
