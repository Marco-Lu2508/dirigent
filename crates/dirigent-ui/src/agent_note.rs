//! Agent notes: rows the agent produced that are neither a reply nor a tool call. Known kinds are collapsed.

use dirigent_types::{Compaction, CompactionReason};
use leptos::prelude::*;

use crate::panels::goal::group_thousands;

/// Kinds the transcript collapses by default (for example `goal_context`).
const COLLAPSED_KINDS: &[&str] = &["goal_context"];

/// What an agent note row shows, computed without the DOM so it can be tested natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentNoteView {
    /// Human label derived from the agent's kind name.
    pub label: String,
    /// The note text.
    pub text: String,
    /// Whether the row starts collapsed.
    pub collapsed: bool,
}

/// Builds the view model for an agent note. `kind` is the agent's own name for the row kind.
#[must_use]
pub fn note_view(kind: &str, text: &str) -> AgentNoteView {
    AgentNoteView {
        label: kind.replace('_', " "),
        text: text.to_owned(),
        collapsed: COLLAPSED_KINDS.contains(&kind),
    }
}

/// Renders one agent note as a row, collapsed when its kind is known to be noisy.
#[must_use]
pub fn agent_note(kind: &str, text: &str) -> impl IntoView {
    let view_model = note_view(kind, text);
    if view_model.collapsed {
        view! {
            <details class="agent-note">
                <summary>{view_model.label}</summary>
                <p>{view_model.text}</p>
            </details>
        }
        .into_any()
    } else {
        view! {
            <div class="agent-note">
                <p class="agent-note-label">{view_model.label}</p>
                <p>{view_model.text}</p>
            </div>
        }
        .into_any()
    }
}

/// What the compaction divider adds to its summary: how large the context was and why it was compacted. The
/// section always starts collapsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionDetails {
    /// For example "12,000 tokens before".
    pub tokens_before: Option<String>,
    /// For example "threshold".
    pub reason: Option<String>,
    /// The details start collapsed.
    pub collapsed: bool,
}

/// The collapsed details of a compaction.
#[must_use]
pub fn compaction_details(compaction: &Compaction) -> CompactionDetails {
    CompactionDetails {
        tokens_before: compaction.tokens_before.map(|n| format!("{} tokens before", group_thousands(n))),
        reason: compaction.reason.as_ref().map(|reason| match reason {
            CompactionReason::Manual => "manual".to_owned(),
            CompactionReason::Threshold => "threshold".to_owned(),
            CompactionReason::Overflow => "overflow".to_owned(),
            CompactionReason::Other(text) => text.clone(),
        }),
        collapsed: true,
    }
}

/// The collapsed "tokens before" details for a compaction divider. The divider (CV-21) embeds this under its heading.
#[allow(dead_code)] // Embedded by the compaction divider once CV-21 and PR-T8 are merged together.
#[must_use]
pub fn compaction_meta(compaction: &Compaction) -> Option<impl IntoView> {
    let details = compaction_details(compaction);
    let summary = details.tokens_before?;
    let reason = details.reason.map(|r| format!("Reason: {r}"));
    Some(view! {
        <details class="compaction-details">
            <summary>{summary}</summary>
            {reason.map(|r| view! { <p class="muted">{r}</p> })}
        </details>
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::CompactionStatus;

    #[test]
    fn goal_context_starts_collapsed() {
        let view_model = note_view("goal_context", "Objective: ship");
        assert!(view_model.collapsed);
        assert_eq!(view_model.label, "goal context");
    }

    #[test]
    fn unknown_kind_is_shown_expanded() {
        let view_model = note_view("autonomy_status", "2 of 5 turns");
        assert!(!view_model.collapsed);
        assert_eq!(view_model.label, "autonomy status");
        assert_eq!(view_model.text, "2 of 5 turns");
    }

    #[test]
    fn a_compaction_shows_tokens_before_and_starts_collapsed() {
        let mut compaction = Compaction::new("c1", CompactionStatus::Completed);
        compaction.tokens_before = Some(12_000);
        compaction.reason = Some(CompactionReason::Threshold);
        let details = compaction_details(&compaction);
        assert_eq!(details.tokens_before.as_deref(), Some("12,000 tokens before"));
        assert_eq!(details.reason.as_deref(), Some("threshold"));
        assert!(details.collapsed);
        compaction.tokens_before = None;
        assert_eq!(compaction_details(&compaction).tokens_before, None);
    }
}
