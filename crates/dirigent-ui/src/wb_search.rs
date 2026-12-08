//! Universal Codeg-style search & quick-jump overlay (`Ctrl/Cmd+K`).

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;

use crate::actions::open;
use crate::app::Ctx;
use crate::state::Panel;
use crate::wb_icons as ico;
use crate::wb_state::{WorkbenchState, status_dot_class};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum SearchTab {
    #[default]
    All,
    Sessions,
    Agents,
    Commands,
}

const COMMANDS: &[(&str, Panel)] = &[
    ("Conversations", Panel::Sessions),
    ("Automations & Schedules", Panel::Schedules),
    ("To-dos & Tasks", Panel::Tasks),
    ("Repository (Issues & PRs)", Panel::Forge),
    ("Git Changes & Diffs", Panel::Git),
    ("Token Usage & Cost", Panel::Usage),
    ("Infinite Canvas", Panel::Canvas),
    ("Agents Catalog", Panel::Agents),
    ("Skills & MCP", Panel::Capabilities),
    ("Personal Assistants", Panel::Personal),
    ("Hermes Admin", Panel::Admin),
    ("Projects", Panel::Projects),
    ("History", Panel::History),
    ("Logs", Panel::Logs),
    ("Browser", Panel::Browser),
    ("Activity & Alerts", Panel::Activity),
    ("Split Layout", Panel::Layout),
    ("Settings", Panel::Settings),
];

/// Modal overlay opened via `Ctrl/Cmd+K` or the topbar Search pill.
#[component]
pub fn UniversalSearch(ctx: Ctx) -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let query = RwSignal::new(String::new());
    let active_tab = RwSignal::new(SearchTab::All);

    let close = move || {
        wb.update(|w| w.search_open = false);
        query.set(String::new());
    };

    let tab_btn = move |t: SearchTab, label: &'static str| {
        view! {
            <button
                type="button"
                class="wb-cat-pill"
                aria-pressed=move || (active_tab.get() == t).to_string()
                on:click=move |_| active_tab.set(t)
            >
                {label}
            </button>
        }
    };

    view! {
        <Show when=move || wb.with(|w| w.search_open)>
            <div class="wb-modal-backdrop" role="presentation" on:click=move |_| close()>
                <div
                    class="wb-search-modal"
                    role="dialog"
                    aria-modal="true"
                    aria-label="Search workspace"
                    on:click=move |ev| ev.stop_propagation()
                    on:keydown=move |ev: KeyboardEvent| {
                        if ev.key() == "Escape" {
                            close();
                        }
                    }
                >
                    <div class="wb-search-input-row">
                        {ico::icon(ico::SEARCH, 16)}
                        <input
                            type="search"
                            autofocus=true
                            placeholder="Search conversations, agents or panels…"
                            prop:value=move || query.get()
                            on:input=move |ev| query.set(event_target_value(&ev))
                        />
                        <button type="button" class="wb-mini-btn" aria-label="Close search" on:click=move |_| close()>
                            {ico::icon(ico::CLOSE, 14)}
                        </button>
                    </div>
                    <div class="wb-search-tabs">
                        {tab_btn(SearchTab::All, "All")}
                        {tab_btn(SearchTab::Sessions, "Conversations")}
                        {tab_btn(SearchTab::Agents, "Agents")}
                        {tab_btn(SearchTab::Commands, "Panels")}
                    </div>
                    <SearchResults ctx=ctx wb=wb query=query active_tab=active_tab />
                </div>
            </div>
        </Show>
    }
}

#[component]
fn SearchResults(
    ctx: Ctx,
    wb: RwSignal<WorkbenchState>,
    query: RwSignal<String>,
    active_tab: RwSignal<SearchTab>,
) -> impl IntoView {
    let close = move || {
        wb.update(|w| w.search_open = false);
        query.set(String::new());
    };
    let filtered_sessions = move || {
        let q = query.get().trim().to_ascii_lowercase();
        ctx.state.with(|s| {
            s.sessions
                .iter()
                .filter(|info| {
                    q.is_empty()
                        || info.title.to_ascii_lowercase().contains(&q)
                        || info.agent_id.as_str().to_ascii_lowercase().contains(&q)
                })
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    let filtered_agents = move || {
        let q = query.get().trim().to_ascii_lowercase();
        ctx.state.with(|s| {
            s.agents
                .iter()
                .filter(|a| a.available && (q.is_empty() || a.name.to_ascii_lowercase().contains(&q)))
                .take(6)
                .cloned()
                .collect::<Vec<_>>()
        })
    };
    let filtered_commands = move || {
        let q = query.get().trim().to_ascii_lowercase();
        COMMANDS
            .iter()
            .filter(|(label, _)| q.is_empty() || label.to_ascii_lowercase().contains(&q))
            .copied()
            .take(8)
            .collect::<Vec<_>>()
    };

    view! {
        <div class="wb-search-results">
                        <Show when=move || matches!(active_tab.get(), SearchTab::All | SearchTab::Sessions) && !filtered_sessions().is_empty()>
                            <p class="wb-search-group">"Conversations"</p>
                            <For
                                each=filtered_sessions
                                key=|s| s.id.clone()
                                children=move |s| {
                                    let id = s.id.clone();
                                    let dot = status_dot_class(&s.state);
                                    let title = if s.title.trim().is_empty() { s.agent_id.to_string() } else { s.title.clone() };
                                    view! {
                                        <button type="button" class="wb-search-item" on:click=move |_| {
                                            wb.update(|w| w.ensure_tab(&id));
                                            ctx.state.update(|st| st.panel = Panel::Sessions);
                                            open(ctx, id.clone());
                                            close();
                                        }>
                                            <span class=format!("wb-dot {dot}") aria-hidden="true"></span>
                                            <span class="wb-search-item-title">{title}</span>
                                            <span class="wb-search-item-meta">{s.agent_id.to_string()}</span>
                                        </button>
                                    }
                                }
                            />
                        </Show>

                        <Show when=move || matches!(active_tab.get(), SearchTab::All | SearchTab::Agents) && !filtered_agents().is_empty()>
                            <p class="wb-search-group">"Start new chat with"</p>
                            <For
                                each=filtered_agents
                                key=|a| a.id.clone()
                                children=move |a| {
                                    let id = a.id.clone();
                                    view! {
                                        <button type="button" class="wb-search-item" on:click=move |_| {
                                            wb.update(|w| w.draft_agent = Some(id.clone()));
                                            ctx.state.update(|st| {
                                                st.panel = Panel::Sessions;
                                                st.open = None;
                                            });
                                            close();
                                        }>
                                            {ico::icon(ico::BOT, 14)}
                                            <span class="wb-search-item-title">{a.name}</span>
                                            <span class="wb-search-item-meta">"New conversation"</span>
                                        </button>
                                    }
                                }
                            />
                        </Show>

                        <Show when=move || matches!(active_tab.get(), SearchTab::All | SearchTab::Commands) && !filtered_commands().is_empty()>
                            <p class="wb-search-group">"Workspace panels"</p>
                            <For
                                each=filtered_commands
                                key=|(label, _)| *label
                                children=move |(label, target)| {
                                    view! {
                                        <button type="button" class="wb-search-item" on:click=move |_| {
                                            ctx.state.update(|st| st.panel = target);
                                            close();
                                        }>
                                            {ico::icon(ico::CHEVRON_R, 14)}
                                            <span class="wb-search-item-title">{label}</span>
                                        </button>
                                    }
                                }
                            />
                        </Show>
        </div>
    }
}
