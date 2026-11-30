//! Agent notes: rows the agent produced that are neither a reply nor a tool call. Known kinds are collapsed.

use leptos::prelude::*;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
