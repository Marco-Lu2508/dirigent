//! Universal Codeg-style search & quick-jump overlay (`Ctrl/Cmd+K`).
//!
//! Keyboard contract: the input keeps focus; `ArrowDown`/`ArrowUp` move a visible active row, `Enter` runs the
//! active row, `Escape` closes. One flattened [`Row`] list drives both rendering and keyboard dispatch, so the
//! active index can never point at a row the mouse would treat differently. Mouse hover moves the active row too.

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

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

/// Group a result row belongs to, for the section headings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowGroup {
    Sessions,
    Agents,
    Panels,
}

/// One rendered result: its group heading, title, meta line and the jump it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    group: RowGroup,
    title: String,
    meta: String,
    jump: Jump,
}

/// What activating a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Jump {
    Session(dirigent_types::SessionId),
    Agent(dirigent_types::AgentId),
    Panel(Panel),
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

/// Moves the active row by `delta` within `len` rows, wrapping at both ends. An empty list stays at 0.
#[must_use]
pub fn move_active(current: usize, delta: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let len_i = i32::try_from(len).unwrap_or(i32::MAX);
    let cur = i32::try_from(current.min(len - 1)).unwrap_or(0);
    let next = cur.checked_add(delta).map_or(cur, |value| value.rem_euclid(len_i));
    usize::try_from(next.rem_euclid(len_i)).unwrap_or(0)
}

/// Clamps the active row after the result list changes (query or tab): an index past the end falls back to the
/// last row, so Enter never targets a vanished row.
#[must_use]
pub fn clamp_active(current: usize, len: usize) -> usize {
    if len == 0 { 0 } else { current.min(len - 1) }
}

/// The flattened result rows for `query` and `tab`, in render order (sessions, agents, panels).
fn search_rows(ctx: Ctx, query: &str, tab: SearchTab) -> Vec<Row> {
    let q = query.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    ctx.state.with(|s| {
        if matches!(tab, SearchTab::All | SearchTab::Sessions) {
            for info in s
                .sessions
                .iter()
                .filter(|info| {
                    q.is_empty()
                        || info.title.to_ascii_lowercase().contains(&q)
                        || info.agent_id.as_str().to_ascii_lowercase().contains(&q)
                })
                .take(8)
            {
                let title =
                    if info.title.trim().is_empty() { info.agent_id.to_string() } else { info.title.clone() };
                out.push(Row {
                    group: RowGroup::Sessions,
                    title,
                    meta: info.agent_id.to_string(),
                    jump: Jump::Session(info.id.clone()),
                });
            }
        }
        if matches!(tab, SearchTab::All | SearchTab::Agents) {
            for agent in s
                .agents
                .iter()
                .filter(|a| a.available && (q.is_empty() || a.name.to_ascii_lowercase().contains(&q)))
                .take(6)
            {
                out.push(Row {
                    group: RowGroup::Agents,
                    title: agent.name.clone(),
                    meta: "New conversation".to_owned(),
                    jump: Jump::Agent(agent.id.clone()),
                });
            }
        }
    });
    if matches!(tab, SearchTab::All | SearchTab::Commands) {
        for (label, target) in COMMANDS
            .iter()
            .filter(|(label, _)| q.is_empty() || label.to_ascii_lowercase().contains(&q))
            .take(8)
        {
            out.push(Row {
                group: RowGroup::Panels,
                title: (*label).to_owned(),
                meta: "Open panel".to_owned(),
                jump: Jump::Panel(*target),
            });
        }
    }
    out
}

/// Heading shown before the first row of each group.
fn group_heading(group: RowGroup) -> &'static str {
    match group {
        RowGroup::Sessions => "Conversations",
        RowGroup::Agents => "Start new chat with",
        RowGroup::Panels => "Workspace panels",
    }
}

/// Modal overlay opened via `Ctrl/Cmd+K` or the topbar Search pill.
#[component]
pub fn UniversalSearch(ctx: Ctx) -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let query = RwSignal::new(String::new());
    let active_tab = RwSignal::new(SearchTab::All);
    let active = RwSignal::new(0_usize);

    let close = move || {
        wb.update(|w| w.search_open = false);
        query.set(String::new());
        active.set(0);
    };

    // Reset the active row whenever the result set can change (query or tab).
    Effect::new(move |_| {
        let _ = query.get();
        let _ = active_tab.get();
        active.set(0);
    });

    let jump_rows = move || search_rows(ctx, &query.get_untracked(), active_tab.get_untracked());

    let run_jump = move |jump: Jump| {
        match jump {
            Jump::Session(id) => {
                wb.update(|w| w.ensure_tab(&id));
                ctx.state.update(|st| st.panel = Panel::Sessions);
                open(ctx, id);
            }
            Jump::Agent(id) => {
                wb.update(|w| w.draft_agent = Some(id));
                ctx.state.update(|st| {
                    st.panel = Panel::Sessions;
                    st.open = None;
                });
            }
            Jump::Panel(target) => ctx.state.update(|st| st.panel = target),
        }
        close();
    };

    let scroll_row_into_view = move |index: usize| {
        if let Some(el) = document()
            .query_selector(&format!(".wb-search-item[data-search-index='{index}']"))
            .ok()
            .flatten()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        {
            el.scroll_into_view();
        }
    };

    let on_modal_key = move |ev: KeyboardEvent| match ev.key().as_str() {
        "Escape" => close(),
        "ArrowDown" => {
            ev.prevent_default();
            let len = jump_rows().len();
            if len > 0 {
                let next = move_active(active.get_untracked(), 1, len);
                active.set(next);
                scroll_row_into_view(next);
            }
        }
        "ArrowUp" => {
            ev.prevent_default();
            let len = jump_rows().len();
            if len > 0 {
                let next = move_active(active.get_untracked(), -1, len);
                active.set(next);
                scroll_row_into_view(next);
            }
        }
        "Enter" => {
            let list = jump_rows();
            let idx = clamp_active(active.get_untracked(), list.len());
            if let Some(row) = list.get(idx) {
                ev.prevent_default();
                run_jump(row.jump.clone());
            }
        }
        _ => {}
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
                    on:keydown=on_modal_key
                >
                    <div class="wb-search-input-row">
                        {ico::icon(ico::SEARCH, 16)}
                        <input
                            type="search"
                            autofocus=true
                            placeholder="Search conversations, agents or panels…"
                            aria-label="Search conversations, agents or panels"
                            aria-controls="wb-search-results"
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
                    <SearchResults ctx=ctx query=query active_tab=active_tab active=active run_jump=Callback::new(move |jump: Jump| run_jump(jump)) />
                </div>
            </div>
        </Show>
    }
}

#[component]
fn SearchResults(
    ctx: Ctx,
    query: RwSignal<String>,
    active_tab: RwSignal<SearchTab>,
    active: RwSignal<usize>,
    run_jump: Callback<Jump>,
) -> impl IntoView {
    let rows = move || search_rows(ctx, &query.get(), active_tab.get());
    view! {
        <div class="wb-search-results" id="wb-search-results" role="listbox" aria-label="Search results">
            {move || {
                let list = rows();
                if list.is_empty() {
                    view! { <p class="wb-search-empty">"No matches. Try a session title, an agent name or a panel."</p> }.into_any()
                } else {
                    let mut previous: Option<RowGroup> = None;
                    list.into_iter()
                        .enumerate()
                        .map(|(index, row)| {
                            let show_heading = previous != Some(row.group);
                            previous = Some(row.group);
                            let heading = group_heading(row.group);
                            let is_active = move || active.get() == index;
                            let jump = row.jump.clone();
                            let meta = row.meta.clone();
                            let title = row.title.clone();
                            let group = row.group;
                            view! {
                                <Show when=move || show_heading>
                                    <p class="wb-search-group">{heading}</p>
                                </Show>
                                <button
                                    type="button"
                                    class="wb-search-item"
                                    role="option"
                                    data-search-index=index.to_string()
                                    aria-selected=move || is_active().to_string()
                                    class:active=is_active
                                    on:mouseenter=move |_| active.set(index)
                                    on:click=move |_| run_jump.run(jump.clone())
                                >
                                    {match group {
                                        RowGroup::Sessions => {
                                            let dot = ctx
                                                .state
                                                .with(|s| match &jump {
                                                    Jump::Session(id) => s
                                                        .sessions
                                                        .iter()
                                                        .find(|info| &info.id == id)
                                                        .map(|info| status_dot_class(&info.state)),
                                                    _ => None,
                                                })
                                                .unwrap_or("dot-closed");
                                            view! { <span class=format!("wb-dot {dot}") aria-hidden="true"></span> }.into_any()
                                        }
                                        RowGroup::Agents => view! { {ico::icon(ico::BOT, 14)} }.into_any(),
                                        RowGroup::Panels => view! { {ico::icon(ico::CHEVRON_R, 14)} }.into_any(),
                                    }}
                                    <span class="wb-search-item-title">{title}</span>
                                    <span class="wb-search-item-meta">{meta}</span>
                                </button>
                            }
                            .into_any()
                        })
                        .collect_view()
                        .into_any()
                }
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{clamp_active, move_active};

    #[test]
    fn move_active_wraps_at_both_ends() {
        assert_eq!(move_active(0, 1, 5), 1);
        assert_eq!(move_active(4, 1, 5), 0);
        assert_eq!(move_active(0, -1, 5), 4);
        assert_eq!(move_active(2, -1, 5), 1);
        assert_eq!(move_active(0, 1, 1), 0);
        assert_eq!(move_active(3, 1, 0), 0);
    }

    #[test]
    fn clamp_active_falls_back_to_the_last_row() {
        assert_eq!(clamp_active(0, 5), 0);
        assert_eq!(clamp_active(7, 5), 4);
        assert_eq!(clamp_active(3, 0), 0);
    }
}
