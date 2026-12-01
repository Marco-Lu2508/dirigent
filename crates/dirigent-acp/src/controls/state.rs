//! The raw controls of a session and the last snapshot that was announced.

use agent_client_protocol::v1::schema::{
    SessionConfigOption, SessionModeId, SessionModeState, SessionUpdate,
};
use dirigent_types::SessionControls;

use super::{LegacyModels, normalise};

/// What the agent reported, kept raw so that every change can be folded in and normalised again.
#[derive(Debug, Default)]
pub(crate) struct ControlState {
    modes: Option<SessionModeState>,
    options: Option<Vec<SessionConfigOption>>,
    legacy: Option<LegacyModels>,
    /// The snapshot last handed out, by [`ControlState::init`] or by a change.
    last: SessionControls,
}

impl ControlState {
    /// Stores the handshake's controls. Not reported as a change: the caller reads [`ControlState::snapshot`].
    pub(crate) fn init(
        &mut self,
        modes: Option<SessionModeState>,
        options: Option<Vec<SessionConfigOption>>,
        legacy: Option<LegacyModels>,
    ) {
        self.modes = modes;
        self.options = options;
        self.legacy = legacy;
        self.last = normalise(self.modes.as_ref(), self.options.as_deref(), self.legacy.as_ref());
    }

    /// The latest snapshot; `None` when the agent reports no controls at all.
    pub(crate) fn snapshot(&self) -> Option<SessionControls> {
        (!self.last.options.is_empty()).then(|| self.last.clone())
    }

    /// Replaces the config options (`config_option_update`, a `session/set_config_option` response).
    pub(crate) fn set_options(&mut self, options: Vec<SessionConfigOption>) -> Option<SessionControls> {
        self.options = Some(options);
        self.refresh()
    }

    /// Records the current mode (`current_mode_update`, a successful `session/set_mode`).
    pub(crate) fn set_mode(&mut self, id: SessionModeId) -> Option<SessionControls> {
        self.modes.as_mut()?.current_mode_id = id;
        self.refresh()
    }

    /// Records the current legacy model after a successful `session/set_model`.
    pub(crate) fn set_legacy_model(&mut self, id: &str) -> Option<SessionControls> {
        id.clone_into(&mut self.legacy.as_mut()?.current);
        self.refresh()
    }

    /// Folds a session update into the state: `config_option_update` and `current_mode_update` change it, every other
    /// update does not. Returns the new snapshot when it differs from the last one.
    pub(crate) fn fold(&mut self, update: &SessionUpdate) -> Option<SessionControls> {
        match update {
            SessionUpdate::ConfigOptionUpdate(update) => self.set_options(update.config_options.clone()),
            SessionUpdate::CurrentModeUpdate(update) => self.set_mode(update.current_mode_id.clone()),
            _ => None,
        }
    }

    /// Normalises again; returns the snapshot only when it differs from the last one.
    fn refresh(&mut self) -> Option<SessionControls> {
        let next = normalise(self.modes.as_ref(), self.options.as_deref(), self.legacy.as_ref());
        if next == self.last {
            return None;
        }
        self.last = next.clone();
        Some(next)
    }
}
