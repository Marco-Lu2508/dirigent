//! Sidebar: agents with a "New session" button, and the sessions list, most recent first.

use dirigent_types::{SessionInfo, SessionState};
use leptos::prelude::*;

use crate::actions::{create_session, open};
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

/// Sidebar with agents and sessions.
#[component]
pub fn Sidebar(ctx: Ctx) -> impl IntoView {
    let agents = move || ctx.state.with(|s| s.agents.clone());
    let sessions = move || {
        let mut list: Vec<SessionInfo> = ctx.state.with(|s| s.sessions.clone());
        list.sort_by_key(|session| std::cmp::Reverse(session.updated_at_ms));
        list
    };
    let is_open = move |id: &dirigent_types::SessionId| ctx.state.with(|s| s.open.as_ref() == Some(id));

    view! {
        <aside class="sidebar" aria-label="Agents and sessions">
            <h2>"Agents"</h2>
            <ul class="agents">
                <For
                    each=agents
                    key=|agent| agent.id.clone()
                    children=move |agent| {
                        let id = agent.id.clone();
                        let label = format!("New session with {}", agent.name);
                        view! {
                            <li>
                                <button
                                    type="button"
                                    disabled=!agent.available
                                    aria-label=label
                                    on:click=move |_| create_session(ctx, id.clone())
                                >
                                    "New session"
                                </button>
                                <span class="muted">{agent.name.clone()}</span>
                            </li>
                        }
                    }
                />
            </ul>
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
        </aside>
    }
}
