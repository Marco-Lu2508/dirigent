//! Picks the user made that the agent has not confirmed yet. Pure state, tested natively.

use std::collections::BTreeMap;
use std::time::Duration;

use dirigent_types::{ControlValue, SessionControls};

/// How long a pick may wait for a confirming snapshot before it is reverted.
pub const PENDING_TIMEOUT: Duration = Duration::from_secs(10);

/// One pick the user made that the agent has not confirmed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The value the user picked.
    pub value: ControlValue,
    /// Identifies this pick, so a timer only reverts the pick that started it.
    pub token: u64,
}

/// Picks not yet confirmed by a snapshot, by control id, for one session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingPicks {
    /// Pending picks by control id.
    pub by_control: BTreeMap<String, Pending>,
    /// Last token handed out.
    last_token: u64,
}

impl PendingPicks {
    /// Records a pick, replacing an earlier pending pick of the same control, and returns its token.
    pub fn pick(&mut self, control_id: &str, value: ControlValue) -> u64 {
        self.last_token += 1;
        let token = self.last_token;
        self.by_control.insert(control_id.to_owned(), Pending { value, token });
        token
    }

    /// The pending pick of a control, if any.
    #[must_use]
    pub fn get(&self, control_id: &str) -> Option<&Pending> {
        self.by_control.get(control_id)
    }

    /// Drops the pending pick of a control, for example after the request failed.
    pub fn remove(&mut self, control_id: &str) {
        self.by_control.remove(control_id);
    }

    /// Clears every pending pick whose control the snapshot carries; the agent's value is then shown, even when it
    /// differs from the pick.
    pub fn confirm(&mut self, controls: &SessionControls) {
        self.by_control.retain(|id, _| controls.get(id).is_none());
    }

    /// Reverts a pick whose timer fired, if it is still the pick that started the timer. Returns whether it reverted.
    pub fn expire(&mut self, control_id: &str, token: u64) -> bool {
        if self.by_control.get(control_id).is_some_and(|pending| pending.token == token) {
            self.by_control.remove(control_id);
            return true;
        }
        false
    }
}
