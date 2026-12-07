//! Tab list of the terminal panel: the terminals of the open session, the active one, and the pure edits (new, rename,
//! close). Terminal ids are opaque server strings; the active id lives here, not in browser storage.

use dirigent_types::TerminalId;

/// One tab: a terminal and the label shown for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// Terminal the tab shows.
    pub id: TerminalId,
    /// Label shown in the tab bar.
    pub title: String,
}

/// The tabs of the panel and the active one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tabs {
    /// Tabs in display order.
    pub items: Vec<Tab>,
    /// The tab whose terminal is shown; `None` when there are no tabs.
    pub active: Option<TerminalId>,
}

impl Tabs {
    /// Adds a tab at the end and makes it active. An existing id is not added twice; it is activated instead.
    pub fn add(&mut self, id: TerminalId, title: String) {
        if !self.items.iter().any(|tab| tab.id == id) {
            self.items.push(Tab { id: id.clone(), title });
        }
        self.active = Some(id);
    }

    /// Changes the label of a tab. Unknown ids are ignored. Returns whether a tab changed.
    pub fn rename(&mut self, id: &TerminalId, title: String) -> bool {
        match self.items.iter_mut().find(|tab| &tab.id == id) {
            Some(tab) if tab.title != title => {
                tab.title = title;
                true
            }
            _ => false,
        }
    }

    /// Removes a tab. When the active tab goes, the tab before it becomes active, or the first one when it was the
    /// first. Returns whether a tab was removed.
    pub fn close(&mut self, id: &TerminalId) -> bool {
        let Some(index) = self.items.iter().position(|tab| &tab.id == id) else {
            return false;
        };
        self.items.remove(index);
        if self.active.as_ref() == Some(id) {
            self.active = self
                .items
                .get(index.saturating_sub(1).min(self.items.len().saturating_sub(1)))
                .map(|tab| tab.id.clone());
        }
        true
    }

    /// Makes a tab active when it exists. Returns whether it is now the active tab.
    pub fn activate(&mut self, id: &TerminalId) -> bool {
        if self.items.iter().any(|tab| &tab.id == id) {
            self.active = Some(id.clone());
            true
        } else {
            false
        }
    }

    /// Makes the tab after the active one active, wrapping to the first. Returns whether a tab is active afterwards.
    pub fn next(&mut self) -> bool {
        self.step(1)
    }

    /// Makes the tab before the active one active, wrapping to the last. Returns whether a tab is active afterwards.
    pub fn prev(&mut self) -> bool {
        self.step(-1)
    }

    /// Moves the active tab by one place in either direction, wrapping. Without an active tab the first one is taken.
    fn step(&mut self, delta: isize) -> bool {
        let count = self.items.len();
        if count == 0 {
            return false;
        }
        let current = self.active.as_ref().and_then(|id| self.items.iter().position(|tab| &tab.id == id));
        let target = match current {
            Some(index) => (index + count).saturating_add_signed(delta) % count,
            None => 0,
        };
        self.active = Some(self.items[target].id.clone());
        true
    }
}
