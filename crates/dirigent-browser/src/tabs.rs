//! Tab table of the browser service (P4 PB5): which session owns which tab, and the per-session tab cap.
//!
//! The table has no lock of its own. [`crate::service::BrowserService`] holds it under one mutex, only for the map
//! updates in this file, never across a CDP call.

use std::collections::HashMap;

use dirigent_types::{SessionId, TabId};

use crate::cdp::SessionHandle;
use crate::error::BrowserError;

/// One open tab: the target it is, the CDP session attached to it, and the session that owns it.
#[derive(Clone)]
pub struct Tab {
    /// The agent session that opened the tab. Only this session may act on it.
    pub session: SessionId,
    /// The `DevTools` target id, used to close the tab.
    pub target_id: String,
    /// The flattened CDP session of the attached target.
    pub cdp: SessionHandle,
}

/// The tab table: tabs by id, the tab ids of each session, and slots reserved by opens still in flight.
#[derive(Default)]
pub struct Registry {
    sessions: HashMap<SessionId, Vec<TabId>>,
    pending: HashMap<SessionId, u32>,
    tabs: HashMap<TabId, Tab>,
}

impl Registry {
    /// Reserves one tab slot for `session`. Open tabs and reserved slots together must stay below `max`.
    ///
    /// # Errors
    ///
    /// [`BrowserError::TabLimit`] when the session is already at the cap.
    pub fn reserve(&mut self, session: &SessionId, max: u32) -> Result<(), BrowserError> {
        let open = u32::try_from(self.sessions.get(session).map_or(0, Vec::len)).unwrap_or(u32::MAX);
        let pending = self.pending.get(session).copied().unwrap_or(0);
        if open.saturating_add(pending) >= max {
            return Err(BrowserError::TabLimit);
        }
        let slots = self.pending.entry(session.clone()).or_insert(0);
        *slots = slots.saturating_add(1);
        Ok(())
    }

    /// Gives back one slot reserved by [`Registry::reserve`], whether the open succeeded or not.
    pub fn release(&mut self, session: &SessionId) {
        if let Some(slots) = self.pending.get_mut(session) {
            *slots = slots.saturating_sub(1);
            if *slots == 0 {
                self.pending.remove(session);
            }
        }
    }

    /// Records an opened tab under `id` and adds it to its session's list.
    pub fn insert(&mut self, id: TabId, tab: Tab) {
        self.sessions.entry(tab.session.clone()).or_default().push(id.clone());
        self.tabs.insert(id, tab);
    }

    /// Returns the tab `tab` if it exists and belongs to `session`.
    ///
    /// # Errors
    ///
    /// [`BrowserError::UnknownTab`] when the tab is missing or owned by another session.
    pub fn owned(&self, session: &SessionId, tab: &TabId) -> Result<Tab, BrowserError> {
        match self.tabs.get(tab) {
            Some(found) if &found.session == session => Ok(found.clone()),
            _ => Err(BrowserError::UnknownTab(tab.clone())),
        }
    }

    /// Removes one tab of `session` from the table and returns its target id.
    ///
    /// # Errors
    ///
    /// [`BrowserError::UnknownTab`] when the tab is missing or owned by another session.
    pub fn remove(&mut self, session: &SessionId, tab: &TabId) -> Result<String, BrowserError> {
        let target = self.owned(session, tab)?.target_id;
        self.tabs.remove(tab);
        let emptied = self.sessions.get_mut(session).is_some_and(|ids| {
            ids.retain(|id| id != tab);
            ids.is_empty()
        });
        if emptied {
            self.sessions.remove(session);
        }
        Ok(target)
    }

    /// The ids of the tabs `session` owns, without removing them.
    #[must_use]
    pub fn tab_ids(&self, session: &SessionId) -> Vec<TabId> {
        self.sessions.get(session).cloned().unwrap_or_default()
    }

    /// Removes every tab of `session` from the table and returns their target ids. A second call returns nothing.
    pub fn take_session(&mut self, session: &SessionId) -> Vec<String> {
        let ids = self.sessions.remove(session).unwrap_or_default();
        ids.iter().filter_map(|id| self.tabs.remove(id)).map(|tab| tab.target_id).collect()
    }
}
