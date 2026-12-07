//! Delegation progress cards (CO11): one card per delegation, fed by `OrchEvent::DelegationProgress`. Pure state; the
//! DOM is in `orch_ui.rs`. The turn count never decreases, so an event that arrives late cannot roll a card back.
#![allow(dead_code)] // Accessors are read by the card component only on wasm32 builds.

use dirigent_types::{DelegationId, OrchEvent, SessionState};

/// The `kind` of the transcript note the server writes into the parent when a delegation ends.
pub const SUMMARY_KIND: &str = "delegation_summary";

/// One delegation as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationCard {
    /// The delegation.
    pub id: DelegationId,
    /// State of the child session.
    pub status: SessionState,
    /// Agent turns taken; never decreases.
    pub turns: u32,
    /// The child's last message excerpt, verbatim (the server limits it to 240 characters).
    pub excerpt: Option<String>,
    /// Time of the last change applied, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
}

/// What a card shows, computed without the DOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardView {
    /// Status label.
    pub status: &'static str,
    /// Turns taken.
    pub turns: u32,
    /// The excerpt, exactly as received (untrusted: render as a text node).
    pub excerpt: Option<String>,
    /// The child session has ended.
    pub finished: bool,
}

impl DelegationCard {
    /// The view model of the card.
    #[must_use]
    pub fn view(&self) -> CardView {
        let (status, finished) = match self.status {
            SessionState::Starting => ("Starting", false),
            SessionState::Idle => ("Idle", false),
            SessionState::Running => ("Running", false),
            SessionState::AwaitingPermission => ("Waiting for permission", false),
            SessionState::AwaitingInput => ("Waiting for input", false),
            SessionState::Failed { .. } => ("Failed", true),
            SessionState::Closed => ("Closed", true),
        };
        CardView { status, turns: self.turns, excerpt: self.excerpt.clone(), finished }
    }
}

/// All delegation cards, in the order their first event arrived.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DelegationsState {
    cards: Vec<DelegationCard>,
}

impl DelegationsState {
    /// Folds one event; events of other kinds are ignored. An event with fewer turns than the card has, or the same
    /// turns and an older timestamp, is out of order and ignored.
    pub fn apply(&mut self, event: &OrchEvent) {
        let OrchEvent::DelegationProgress { delegation, progress } = event else { return };
        let next = DelegationCard {
            id: delegation.clone(),
            status: progress.status.clone(),
            turns: progress.turns,
            excerpt: progress.last_message_excerpt.clone(),
            updated_at_ms: progress.updated_at_ms,
        };
        match self.cards.iter_mut().find(|c| c.id == *delegation) {
            Some(card) => {
                let stale = next.turns < card.turns
                    || (next.turns == card.turns && next.updated_at_ms < card.updated_at_ms);
                if !stale {
                    *card = next;
                }
            }
            None => self.cards.push(next),
        }
    }

    /// The card of a delegation.
    #[must_use]
    pub fn card(&self, id: &DelegationId) -> Option<&DelegationCard> {
        self.cards.iter().find(|c| &c.id == id)
    }

    /// Cards whose child session has not ended; ended ones are shown by the parent's summary item.
    pub fn live(&self) -> impl Iterator<Item = &DelegationCard> {
        self.cards.iter().filter(|c| !c.view().finished)
    }
}
