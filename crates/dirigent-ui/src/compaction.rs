//! The divider that marks a context compaction in the transcript. Drawn by CV-21.
//!
//! [`compaction_view`] is the pure view model, tested natively. The component adds the spinner, which shows only
//! while the session runs and the compaction is still in progress.

use dirigent_types::{Compaction, CompactionStatus, SessionState};
use leptos::prelude::*;

use crate::app::Ctx;
use crate::code_block::MarkdownBody;

/// What the divider shows for one compaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionView {
    /// The heading, for example `Context compacted`.
    pub heading: &'static str,
    /// The summary text the agent shared, if any.
    pub summary: Option<String>,
    /// Failure detail for the second line, if any.
    pub note: Option<String>,
}

/// Maps a compaction to its divider text. The summary is shown only for a completed compaction.
#[must_use]
pub fn compaction_view(compaction: &Compaction) -> CompactionView {
    let blank = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
    match compaction.status {
        CompactionStatus::InProgress => {
            CompactionView { heading: "Compacting context", summary: None, note: None }
        }
        CompactionStatus::Completed => {
            CompactionView { heading: "Context compacted", summary: blank(&compaction.summary), note: None }
        }
        CompactionStatus::Failed => CompactionView {
            heading: "Context compaction failed",
            summary: None,
            note: blank(&compaction.error),
        },
        CompactionStatus::Cancelled => {
            CompactionView { heading: "Context compaction cancelled", summary: None, note: None }
        }
        CompactionStatus::Other => {
            CompactionView { heading: "Context compaction", summary: None, note: None }
        }
    }
}

/// Whether the spinner shows: the session is running and the compaction is still in progress.
#[must_use]
pub fn spinner_visible(compaction: &Compaction, session: Option<&SessionState>) -> bool {
    compaction.status == CompactionStatus::InProgress && matches!(session, Some(SessionState::Running))
}

/// A compaction divider. Its summary sits in a collapsible section rendered as Markdown.
#[component]
pub fn CompactionItem(ctx: Ctx, compaction: Compaction) -> impl IntoView {
    let view = compaction_view(&compaction);
    let running = move || {
        let state = ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            s.sessions.iter().find(|info| &info.id == id).map(|info| info.state.clone())
        });
        spinner_visible(&compaction, state.as_ref())
    };
    let summary = view.summary.clone();
    view! {
        <div class="compaction" role="separator" aria-label=view.heading>
            <span class="compaction-heading">{view.heading}</span>
            <Show when=running>
                <span class="compaction-spinner" role="status">"Compacting…"</span>
            </Show>
            {view.note.map(|note| view! { <p class="compaction-note">{note}</p> })}
            {summary.map(|text| view! {
                <details class="compaction-summary">
                    <summary>"Summary"</summary>
                    <MarkdownBody ctx=ctx text=text complete=true />
                </details>
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compaction(status: CompactionStatus) -> Compaction {
        let mut item = Compaction::new("c1", status);
        item.summary = Some("Kept the API.".into());
        item.error = Some("out of budget".into());
        item
    }

    #[test]
    fn divider_text_per_status() {
        let in_progress = compaction_view(&compaction(CompactionStatus::InProgress));
        assert_eq!(in_progress.heading, "Compacting context");
        assert_eq!(in_progress.summary, None);

        let done = compaction_view(&compaction(CompactionStatus::Completed));
        assert_eq!(done.heading, "Context compacted");
        assert_eq!(done.summary.as_deref(), Some("Kept the API."));
        assert_eq!(done.note, None);

        let failed = compaction_view(&compaction(CompactionStatus::Failed));
        assert_eq!(failed.heading, "Context compaction failed");
        assert_eq!(failed.note.as_deref(), Some("out of budget"));
        assert_eq!(failed.summary, None);

        let cancelled = compaction_view(&compaction(CompactionStatus::Cancelled));
        assert_eq!(cancelled.heading, "Context compaction cancelled");
        assert_eq!(cancelled.summary, None);

        let other = compaction_view(&compaction(CompactionStatus::Other));
        assert_eq!(other.heading, "Context compaction");
    }

    #[test]
    fn blank_summary_and_error_are_hidden() {
        let mut item = compaction(CompactionStatus::Completed);
        item.summary = Some("   ".into());
        assert_eq!(compaction_view(&item).summary, None);
        item.status = CompactionStatus::Failed;
        item.error = Some(String::new());
        assert_eq!(compaction_view(&item).note, None);
    }

    #[test]
    fn spinner_only_while_running_and_in_progress() {
        let running = compaction(CompactionStatus::InProgress);
        assert!(spinner_visible(&running, Some(&SessionState::Running)));
        assert!(!spinner_visible(&running, Some(&SessionState::Idle)));
        assert!(!spinner_visible(&running, None));
        let done = compaction(CompactionStatus::Completed);
        assert!(!spinner_visible(&done, Some(&SessionState::Running)));
    }
}
