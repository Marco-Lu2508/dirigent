//! Sidebar: agents with a "New session" button, then the sessions list.

use leptos::prelude::*;

use crate::actions::create_session;
use crate::app::Ctx;
use crate::sidebar_sessions::SessionList;

/// Sidebar with agents and sessions.
#[component]
pub fn Sidebar(ctx: Ctx) -> impl IntoView {
    let agents = move || ctx.state.with(|s| s.agents.clone());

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
            <SessionList ctx=ctx />
        </aside>
    }
}
