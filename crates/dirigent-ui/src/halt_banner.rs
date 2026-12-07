//! The global halt banner (CO11): state and view model. It is visible while the halt is engaged, on every page. The
//! release control is shown to the user role only. DOM and the release call are in `orch_ui.rs`.
#![allow(dead_code)] // The view model is read by the banner component only on wasm32 builds.

use dirigent_types::OrchEvent;

/// Text of the banner.
pub const HALT_MESSAGE: &str = "All agent work is halted.";

/// Whether the global halt is engaged, as the last `Halted` event said.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HaltState {
    /// The halt is engaged.
    pub engaged: bool,
}

impl HaltState {
    /// Folds one event; events of other kinds are ignored.
    pub fn apply(&mut self, event: &OrchEvent) {
        if let OrchEvent::Halted { engaged } = event {
            self.engaged = *engaged;
        }
    }
}

/// The role of the person at the browser. The UI session is always a user session; agents never see the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiRole {
    /// The user.
    User,
}

/// What the banner shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerView {
    /// The message.
    pub message: &'static str,
    /// Whether the release control is shown.
    pub can_release: bool,
}

/// The banner for `state` and `role` (`None`: the role is unknown). `None` while the halt is not engaged.
#[must_use]
pub fn banner(state: HaltState, role: Option<UiRole>) -> Option<BannerView> {
    state
        .engaged
        .then_some(BannerView { message: HALT_MESSAGE, can_release: matches!(role, Some(UiRole::User)) })
}
