//! The sessions list in the sidebar, most recently updated first.

use dirigent_types::{SessionId, SessionInfo, SessionState};
use leptos::prelude::*;

use crate::actions::open;
use crate::app::Ctx;

/// Label and CSS class of a state badge.
#[must_use]
pub fn state_badge(state: &SessionState) -> (&'static str, &'static str) {
    match state {
        SessionState::Starting => ("starting", "badge-muted"),
        SessionState::Idle => ("idle", "badge-ok"),
        SessionState::Running => ("running", "badge-accent"),
        SessionState::AwaitingPermission => ("awaiting permission", "badge-warn"),
        SessionState::AwaitingInput => ("awaiting input", "badge-warn"),
        SessionState::Failed { .. } => ("failed", "badge-danger"),
        SessionState::Closed => ("closed", "badge-muted"),
    }
}

/// The sessions list. Clicking a row opens the session in the main pane.
#[component]
pub fn SessionList(ctx: Ctx) -> impl IntoView {
    let sessions = move || {
        let mut list: Vec<SessionInfo> = ctx.state.with(|s| s.sessions.clone());
        list.sort_by_key(|session| std::cmp::Reverse(session.updated_at_ms));
        list
    };
    let is_open = move |id: &SessionId| ctx.state.with(|s| s.open.as_ref() == Some(id));

    view! {
        <h2>"Sessions"</h2>
        <ul class="sessions">
            <For
                each=sessions
                key=|session| session.id.clone()
                children=move |session| {
                    let id = session.id.clone();
                    let (badge, class) = state_badge(&session.state);
                    let selected = is_open(&session.id);
                    view! {
                        <li>
                            <button
                                type="button"
                                class="session"
                                aria-current=if selected { "true" } else { "false" }
                                on:click=move |_| open(ctx, id.clone())
                            >
                                <span class="session-title">{session.title.clone()}</span>
                                <span class="muted">{session.agent_id.to_string()}</span>
                                <span class=format!("badge {class}")>{badge}</span>
                            </button>
                        </li>
                    }
                }
            />
        </ul>
    }
}
