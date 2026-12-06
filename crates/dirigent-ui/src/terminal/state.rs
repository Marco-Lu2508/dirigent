//! Terminal state of the browser: one mirror and one stream state per terminal, the tab list, and the fold of
//! `TerminalEvent`. Pure code. A sequence gap only records the terminal; the glue fetches its snapshot and hands it
//! back through [`TerminalsState::apply_snapshot`].

use std::collections::HashMap;

use dirigent_types::{TermSnapshot, TerminalEvent, TerminalId, TerminalInfo, TerminalState};

use super::mirror::{ApplyOutcome, Mirror};
use super::stream::{StreamEvent, StreamState};
use super::tabs::Tabs;

/// What the browser knows about one terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermEntry {
    /// Metadata from the `Created` and `StateChanged` events; `None` until the terminal is announced.
    pub info: Option<TerminalInfo>,
    /// The client grid.
    pub mirror: Mirror,
    /// The connection state of the stream.
    pub stream: StreamState,
}

/// Terminals of the browser and the tab list of the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalsState {
    /// One entry per known terminal.
    pub entries: HashMap<TerminalId, TermEntry>,
    /// Tabs of the panel and the active one.
    pub tabs: Tabs,
    /// Terminals whose frames had a gap; the glue fetches their snapshot.
    pub needs_snapshot: Vec<TerminalId>,
}

impl TerminalsState {
    /// Folds one terminal event into the state.
    pub fn apply_event(&mut self, event: &TerminalEvent) {
        match event {
            TerminalEvent::Created(info) => {
                let entry = self
                    .entries
                    .entry(info.id.clone())
                    .or_insert_with(|| TermEntry::new(info.cols, info.rows));
                entry.info = Some(info.clone());
            }
            TerminalEvent::StateChanged(id, state) => {
                if *state == TerminalState::Closed {
                    self.remove(id);
                } else if let Some(info) = self.entries.get_mut(id).and_then(|entry| entry.info.as_mut()) {
                    info.state = *state;
                }
            }
            TerminalEvent::Frame(id, frame) => {
                let Some(entry) = self.entries.get_mut(id) else {
                    return;
                };
                match entry.mirror.apply_frame(frame.clone()) {
                    ApplyOutcome::Applied => {
                        entry.stream.apply(StreamEvent::Frame { seq: entry.mirror.seq });
                    }
                    ApplyOutcome::Gap { .. } => {
                        entry.stream.apply(StreamEvent::Gap);
                        if !self.needs_snapshot.contains(id) {
                            self.needs_snapshot.push(id.clone());
                        }
                    }
                }
            }
            TerminalEvent::Closed(id) => self.remove(id),
        }
    }

    /// Replaces the grid of a terminal with its snapshot. Returns `false` when the terminal is unknown.
    pub fn apply_snapshot(&mut self, id: &TerminalId, snap: TermSnapshot) -> bool {
        let Some(entry) = self.entries.get_mut(id) else {
            return false;
        };
        let seq = snap.seq;
        entry.mirror.apply_snapshot(snap);
        entry.stream.apply(StreamEvent::Snapshot { seq });
        self.needs_snapshot.retain(|pending| pending != id);
        true
    }

    /// Takes the terminals whose snapshot must be fetched.
    pub fn take_snapshot_requests(&mut self) -> Vec<TerminalId> {
        std::mem::take(&mut self.needs_snapshot)
    }

    fn remove(&mut self, id: &TerminalId) {
        self.entries.remove(id);
        self.tabs.close(id);
        self.needs_snapshot.retain(|pending| pending != id);
    }
}

impl TermEntry {
    /// An entry with an empty grid of the given size.
    #[must_use]
    pub fn new(cols: u16, rows: u16) -> Self {
        Self { info: None, mirror: Mirror::new(cols, rows), stream: StreamState::default() }
    }
}
