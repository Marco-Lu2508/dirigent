//! Pure view-model of the Terminal settings pane (TERM17): the TERM0 ranges, the form error text for a number outside
//! its range, the client-side shell hint and the stored values. The pane component lives in `terminal_pane`.

use dirigent_types::Settings;

/// Scrollback lines allowed (inclusive), from the server's `terminal.scrollback` range.
pub const SCROLLBACK_RANGE: (u32, u32) = (1_000, 10_000);
/// Idle minutes allowed (inclusive), from the server's `terminal.idle_minutes` range.
pub const IDLE_RANGE: (u32, u32) = (5, 1_440);

/// The form error text for a number outside `range`, or `None` when it is inside.
#[must_use]
pub fn range_error(value: u32, range: (u32, u32), label: &str) -> Option<String> {
    if (range.0..=range.1).contains(&value) {
        None
    } else {
        Some(format!("{label} must be between {} and {}", range.0, range.1))
    }
}

/// Client-side hint for a shell value. An absolute path with safe characters gives no hint; anything else gets one.
/// This is a warning only: the server (`host_shell`, TERM8) decides, and its refusal is shown on save.
#[must_use]
pub fn shell_warning(shell: &str) -> Option<String> {
    let safe = shell.starts_with('/')
        && shell.len() > 1
        && shell.len() <= 128
        && shell.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'));
    if shell.is_empty() || safe {
        None
    } else {
        Some("The shell should be an absolute path without spaces or shell characters".to_owned())
    }
}

/// The three field values of the pane from the stored settings: shell (empty when unset), scrollback, idle minutes.
#[must_use]
pub fn fields(settings: &Settings) -> (String, u32, u32) {
    let terminal = &settings.terminal;
    (terminal.shell.clone().unwrap_or_default(), terminal.scrollback, terminal.idle_minutes)
}

#[cfg(test)]
mod tests {
    use super::{IDLE_RANGE, SCROLLBACK_RANGE, range_error, shell_warning};

    /// Acceptance 1: scrollback 999 shows the error text, 1000 and 10000 show none.
    #[test]
    fn scrollback_999_errors_and_the_bounds_do_not() {
        assert!(range_error(999, SCROLLBACK_RANGE, "Scrollback").is_some());
        assert!(range_error(1_000, SCROLLBACK_RANGE, "Scrollback").is_none());
        assert!(range_error(10_000, SCROLLBACK_RANGE, "Scrollback").is_none());
        assert!(range_error(10_001, SCROLLBACK_RANGE, "Scrollback").is_some());
    }

    /// Acceptance 2: idle minutes 4 errors, 5 does not.
    #[test]
    fn idle_4_errors_and_5_does_not() {
        assert!(range_error(4, IDLE_RANGE, "Idle minutes").is_some());
        assert!(range_error(5, IDLE_RANGE, "Idle minutes").is_none());
        assert!(range_error(1_440, IDLE_RANGE, "Idle minutes").is_none());
    }

    #[test]
    fn shell_with_metacharacters_is_only_a_hint() {
        assert!(shell_warning("/bin/sh; rm").is_some());
        assert!(shell_warning("/bin/bash").is_none());
        assert!(shell_warning("").is_none());
    }
}
