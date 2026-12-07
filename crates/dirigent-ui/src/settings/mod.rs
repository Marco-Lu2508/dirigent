//! Settings panes of P5 PFP7: documents, backup and updates. Each pane has a pure view-model (tested natively) and a
//! component (compiled for the browser). State lives on the server; passphrases are typed into a password field,
//! cleared on submit and never stored in the browser, an event or a URL.

pub mod appearance;
pub mod appearance_view;
pub mod backup;
pub mod docs;
pub mod layout_reset;
pub mod terminal;
pub mod terminal_pane;
pub mod update;
pub mod voice;

use leptos::prelude::*;

use crate::app::Ctx;

/// The three platform panes, mounted in the settings page.
#[component]
pub fn PlatformPanes(ctx: Ctx) -> impl IntoView {
    view! {
        <docs::DocsPane ctx=ctx />
        <backup::BackupPane ctx=ctx />
        <update::UpdatePane ctx=ctx />
        <voice::VoicePane ctx=ctx />
        <appearance::AppearancePane ctx=ctx />
        <terminal_pane::TerminalPane ctx=ctx />
        <layout_reset::LayoutResetButton ctx=ctx />
    }
}

#[cfg(test)]
mod platform_panes {
    use dirigent_types::platform::UpdateStatus;

    use super::backup::{PlanFile, RestorePlanView, confirm_enabled, plan_rows};
    use super::update::{apply_enabled, unsigned_warning};

    fn two_file_plan() -> RestorePlanView {
        RestorePlanView {
            id: "plan-1".to_owned(),
            files: vec![
                PlanFile { name: "settings.json".to_owned(), bytes: 31, exists: true },
                PlanFile { name: "projects.json".to_owned(), bytes: 12, exists: false },
            ],
        }
    }

    fn status(signed: bool, latest: Option<&str>) -> UpdateStatus {
        UpdateStatus { current: "1.0.0".to_owned(), latest: latest.map(str::to_owned), pinned: None, signed }
    }

    /// Acceptance 1: the restore plan view shows one row per file, and confirm stays disabled until the checkbox is set.
    #[test]
    fn restore_plan_shows_two_rows_and_confirm_waits_for_the_checkbox() {
        let plan = two_file_plan();
        assert_eq!(plan_rows(&plan).len(), 2);
        assert!(!confirm_enabled(false, Some(&plan)));
        assert!(confirm_enabled(true, Some(&plan)));
        assert!(!confirm_enabled(true, None));
    }

    /// Acceptance 2: an unsigned release shows a warning and the apply control is disabled.
    #[test]
    fn unsigned_release_warns_and_disables_apply() {
        let unsigned = status(false, Some("1.1.0"));
        assert!(unsigned_warning(&unsigned).is_some());
        assert!(!apply_enabled(&unsigned));
    }

    #[test]
    fn signed_release_enables_apply_and_has_no_warning() {
        let signed = status(true, Some("1.1.0"));
        assert!(unsigned_warning(&signed).is_none());
        assert!(apply_enabled(&signed));
        assert!(!apply_enabled(&status(true, None)), "no verified latest version means nothing to apply");
    }
}
