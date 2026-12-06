//! The Logs viewer (P2 TERM14): pure state (entries, filter, follow-tail, live merge) plus the Leptos panel.
//!
//! The browser never shows text the server did not redact: the list renders `LogEntry` fields as text nodes only.
//!
//! The panel is mounted by the layout host (TERM15); until then nothing here is reachable from `main`, so dead code is
//! allowed for the module (the same pattern as `git/confirm.rs`).
#![allow(dead_code)]

mod download;
pub mod filter;
mod list;
mod net;
pub mod view;

#[cfg(test)]
mod tests;

use dirigent_types::{LogEntry, LogEvent};

use filter::Filter;

/// Ring size the viewer keeps in memory; the oldest entries go first.
pub const MAX_ENTRIES: usize = 10_000;

/// Whether the list follows new entries at the bottom or stays where the user scrolled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Follow {
    /// At the bottom: new entries scroll into view.
    #[default]
    Tail,
    /// The user scrolled up: the position stays.
    Paused,
}

impl Follow {
    /// The state after the user scrolled; `at_bottom` is whether the list is at its end.
    #[must_use]
    pub fn after_scroll(at_bottom: bool) -> Self {
        if at_bottom { Self::Tail } else { Self::Paused }
    }

    /// Whether an appended entry should scroll the list to its end.
    #[must_use]
    pub fn scrolls_on_append(self) -> bool {
        self == Self::Tail
    }
}

/// Generation counter for the 250 ms debounce of the text box: only the latest input applies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Debounce {
    generation: u64,
}

impl Debounce {
    /// Starts a new input and returns its generation.
    pub fn bump(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Whether `generation` is still the latest input.
    #[must_use]
    pub fn is_current(self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// Everything the Logs viewer shows. Updated by the panel's load calls and by [`LogsState::apply_event`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogsState {
    /// Whether the viewer is on screen. Live entries are merged only while it is open.
    pub open: bool,
    /// Entries that match the filter, oldest first, at most [`MAX_ENTRIES`].
    pub entries: Vec<LogEntry>,
    /// The applied filter.
    pub filter: Filter,
    /// Follow-tail state of the list.
    pub follow: Follow,
    /// Message for the user (load failure, invalid pattern, audit line). Shown above the list.
    pub notice: Option<String>,
}

impl LogsState {
    /// Applies one global log event. A live entry joins the list only when the viewer is open, the filter matches it
    /// locally and it is newer than the last entry; otherwise it is ignored.
    pub fn apply_event(&mut self, event: &LogEvent) {
        let LogEvent::Appended(entry) = event;
        if !self.open || !self.filter.matches(entry) {
            return;
        }
        if self.entries.last().is_some_and(|last| entry.seq <= last.seq) {
            return;
        }
        self.entries.push(entry.clone());
        cap_entries(&mut self.entries);
    }

    /// Replaces the list with a loaded result, keeping the cap.
    pub fn replace_entries(&mut self, mut entries: Vec<LogEntry>) {
        cap_entries(&mut entries);
        self.entries = entries;
    }
}

/// Drops the oldest entries until at most [`MAX_ENTRIES`] remain.
pub fn cap_entries(entries: &mut Vec<LogEntry>) {
    if entries.len() > MAX_ENTRIES {
        let excess = entries.len() - MAX_ENTRIES;
        entries.drain(..excess);
    }
}
