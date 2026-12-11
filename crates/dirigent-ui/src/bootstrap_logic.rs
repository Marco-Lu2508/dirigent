//! Bootstrap outcome and the resync guard (audit 05 F03/F04), as pure decisions.
//!
//! A bootstrap failure other than 401 used to leave the gate on `Loading`, so the app showed "Connecting…"
//! forever. Now it becomes a `Failed` gate with the server's message and a retry button
//! ([`boot_action`]). A resync used to spawn one full reload per gapped event — dozens in parallel while one
//! was already running; [`begin_resync`] admits only the first until it finishes.

/// What the app must do after a failed bootstrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootAction {
    /// The server answered 401: show the pairing form.
    Pairing,
    /// The first bootstrap failed: show the failure screen with a retry button.
    Failed,
    /// A reload failed while the workspace is already up: keep showing it and report to the banner only.
    BannerOnly,
}

/// Decides the reaction to a bootstrap error with HTTP `status` (`0` when no answer arrived). `gate_loading`
/// is true while the very first bootstrap is still running.
#[must_use]
pub const fn boot_action(gate_loading: bool, status: u16) -> BootAction {
    if status == 401 {
        BootAction::Pairing
    } else if gate_loading {
        BootAction::Failed
    } else {
        BootAction::BannerOnly
    }
}

/// Admits a resync when none is in flight: marks `in_flight` and returns true. Returns false (and changes
/// nothing) while a resync is already running, so a storm of gapped events spawns exactly one reload.
pub fn begin_resync(in_flight: &mut bool) -> bool {
    if *in_flight {
        return false;
    }
    *in_flight = true;
    true
}

#[cfg(test)]
mod tests {
    use super::{BootAction, begin_resync, boot_action};

    #[test]
    fn first_bootstrap_failure_is_the_failed_gate_not_forever_loading() {
        // 401 pairs, everything else on the first load fails loudly instead of spinning on "Connecting…".
        assert_eq!(boot_action(true, 401), BootAction::Pairing);
        assert_eq!(boot_action(true, 500), BootAction::Failed);
        assert_eq!(boot_action(true, 0), BootAction::Failed, "a network error before any answer");
        assert_eq!(boot_action(true, 403), BootAction::Failed);
    }

    #[test]
    fn a_failed_reload_keeps_the_workspace_up() {
        assert_eq!(boot_action(false, 500), BootAction::BannerOnly);
        assert_eq!(boot_action(false, 0), BootAction::BannerOnly);
        // Losing the pairing mid-session still goes back to the pairing form.
        assert_eq!(boot_action(false, 401), BootAction::Pairing);
    }

    #[test]
    fn resync_guard_admits_exactly_one_reload() {
        let mut in_flight = false;
        assert!(begin_resync(&mut in_flight), "the first resync runs");
        assert!(!begin_resync(&mut in_flight), "a parallel resync is dropped");
        assert!(!begin_resync(&mut in_flight), "still dropped until the first finishes");
        in_flight = false;
        assert!(begin_resync(&mut in_flight), "after finishing, the next resync runs again");
    }
}
