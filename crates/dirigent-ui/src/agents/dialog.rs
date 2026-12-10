//! Confirmation logic for the agents page: an unreviewed update and an install whose `confirm` text must be echoed back.
//! Pure logic, tested natively. The view renders it and traps focus inside the dialog.

use super::card::{CardAction, CardVm};

/// What the user must do before a confirmed action runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    /// The action waiting for confirmation.
    pub action: CardAction,
    /// Text shown in full. For a community install this is the `confirm` text of the method.
    pub text: String,
    /// Text the user must type back exactly, if any.
    pub echo: Option<String>,
    /// Whether the user ticked the acknowledgement checkbox.
    pub acknowledged: bool,
    /// The user's typed echo.
    pub typed: String,
}

impl Confirm {
    /// Builds the dialog for an action. Returns `None` when the action needs no confirmation.
    #[must_use]
    pub fn for_action(card: &CardVm, action: CardAction) -> Option<Self> {
        match action {
            CardAction::UpdateUnreviewed => Some(Self {
                action,
                text: format!("The new version of {} has not been reviewed. Update anyway?", card.name),
                echo: None,
                acknowledged: false,
                typed: String::new(),
            }),
            CardAction::Install => card.confirm.as_ref().map(|text| Self {
                action,
                text: text.clone(),
                echo: Some(card.name.clone()),
                acknowledged: false,
                typed: String::new(),
            }),
            CardAction::Remove => {
                let (title, body) = super::hub_logic::remove_text(&card.name, card.editable);
                Some(Self {
                    action,
                    text: format!("{title}\n{body}"),
                    echo: None,
                    acknowledged: false,
                    typed: String::new(),
                })
            }
            _ => None,
        }
    }

    /// Whether the confirm button may run the action.
    #[must_use]
    pub fn can_confirm(&self) -> bool {
        self.acknowledged && self.echo.as_ref().is_none_or(|echo| self.typed == *echo)
    }
}

/// Keys the agents list and dialogs react to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Arrow down.
    Down,
    /// Arrow up.
    Up,
    /// Escape.
    Escape,
    /// Home.
    Home,
    /// End.
    End,
}

/// The list row focus moves to after a key, or `None` when the key does not move the list.
/// Wraps at both ends, as an accessible listbox does.
#[must_use]
pub fn next_row(current: usize, len: usize, key: Key) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match key {
        Key::Down => Some((current + 1) % len),
        Key::Up => Some((current + len - 1) % len),
        Key::Home => Some(0),
        Key::End => Some(len - 1),
        Key::Escape => None,
    }
}

/// Where focus returns after a dialog or menu closes with Escape: the control that opened it.
/// Returns `true` when the key closes an open dialog.
#[must_use]
pub fn closes_on(key: Key) -> bool {
    key == Key::Escape
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::card::Chip;
    use dirigent_types::{AgentSource, AuthState, Trust};

    fn card(chip: Chip, confirm: Option<&str>, update_reviewed: Option<bool>) -> CardVm {
        CardVm {
            agent_id: dirigent_types::AgentId::new("fake"),
            name: "Fake agent".into(),
            trust: Trust::Community,
            source: AgentSource::Registry,
            chip,
            auth: AuthState::NotRequired,
            managed: true,
            installed_version: None,
            pinned_version: None,
            size_bytes: None,
            update: update_reviewed.map(|reviewed| dirigent_types::UpdateOffer {
                version: "2.0".into(),
                reviewed,
                channel: None,
            }),
            confirm: confirm.map(str::to_owned),
            progress: None,
            enabled: true,
            editable: true,
        }
    }

    #[test]
    fn unreviewed_update_needs_a_plain_confirmation() {
        let c = card(Chip::Ready, None, Some(false));
        let dialog = Confirm::for_action(&c, CardAction::UpdateUnreviewed).expect("confirmation");
        assert!(dialog.echo.is_none());
        assert!(!dialog.can_confirm());
        let ticked = Confirm { acknowledged: true, ..dialog };
        assert!(ticked.can_confirm());
    }

    #[test]
    fn community_install_needs_the_echoed_name() {
        let c = card(Chip::NeedsInstall, Some("Runs unreviewed code."), None);
        let dialog = Confirm::for_action(&c, CardAction::Install).expect("confirmation");
        assert_eq!(dialog.text, "Runs unreviewed code.");
        let ticked = Confirm { acknowledged: true, ..dialog.clone() };
        assert!(!ticked.can_confirm(), "checkbox alone is not enough");
        let wrong = Confirm { acknowledged: true, typed: "fake".into(), ..dialog.clone() };
        assert!(!wrong.can_confirm(), "the echo must match exactly");
        let right = Confirm { acknowledged: true, typed: "Fake agent".into(), ..dialog };
        assert!(right.can_confirm());
    }

    #[test]
    fn plain_install_has_no_dialog() {
        let c = card(Chip::NeedsInstall, None, None);
        assert!(Confirm::for_action(&c, CardAction::Install).is_none());
    }

    #[test]
    fn arrow_keys_wrap_and_home_end_jump() {
        assert_eq!(next_row(0, 3, Key::Down), Some(1));
        assert_eq!(next_row(2, 3, Key::Down), Some(0));
        assert_eq!(next_row(0, 3, Key::Up), Some(2));
        assert_eq!(next_row(1, 3, Key::Home), Some(0));
        assert_eq!(next_row(1, 3, Key::End), Some(2));
        assert_eq!(next_row(0, 0, Key::Down), None);
    }

    #[test]
    fn escape_closes_and_does_not_move_the_list() {
        assert!(closes_on(Key::Escape));
        assert!(!closes_on(Key::Down));
        assert_eq!(next_row(1, 3, Key::Escape), None);
    }
}
