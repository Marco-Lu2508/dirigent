//! Codeg-style top window chrome (toggles, open conversation tabs, breadcrumb) and bottom status bar.

use dirigent_types::SessionState;
use leptos::prelude::*;

use crate::actions::open;
use crate::app::Ctx;
use crate::state::{AppState, Panel};
use crate::wb_icons as ico;
use crate::wb_state::{WorkbenchState, panel_title, status_dot_class};

/// Top 40px window bar: left toggles, center open-session tabs (or full-page breadcrumb), right pane toggles.
#[component]
pub fn TopChrome(ctx: Ctx) -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let panel = move || ctx.state.with(|s| s.panel);
    let is_sessions = move || panel() == Panel::Sessions;

    view! {
        <header class="wb-topbar">
            <div class="wb-chrome-left">
                <button
                    type="button"
                    class="wb-icon-btn"
                    title="Toggle sidebar (Ctrl/Cmd+B)"
                    aria-label="Toggle sidebar"
                    aria-pressed=move || wb.with(|w| w.sidebar_open).to_string()
                    on:click=move |_| wb.update(|w| w.sidebar_open = !w.sidebar_open)
                >
                    {ico::icon(ico::SIDEBAR, 16)}
                </button>
                <button
                    type="button"
                    class="wb-search-pill"
                    title="Search conversations, agents, commands & files (Ctrl/Cmd+K)"
                    on:click=move |_| wb.update(|w| w.search_open = true)
                >
                    {ico::icon(ico::SEARCH, 14)}
                    <span class="wb-search-label">"Search"</span>
                    <kbd class="wb-kbd">"⌘K"</kbd>
                </button>
            </div>

            <div class="wb-chrome-center">
                <Show when=is_sessions>
                    <TopTabs ctx=ctx wb=wb />
                </Show>
                <Show when=move || !is_sessions()>
                    <div class="wb-breadcrumb">
                        <button
                            type="button"
                            class="wb-crumb-back"
                            on:click=move |_| ctx.state.update(|s| s.panel = Panel::Sessions)
                        >
                            "Conversations"
                        </button>
                        <span class="wb-crumb-sep" aria-hidden="true">"›"</span>
                        <span class="wb-crumb-cur">{move || panel_title(panel())}</span>
                    </div>
                </Show>
            </div>

            <ChromeActions ctx=ctx wb=wb />
        </header>
    }
}

#[component]
fn TopTabs(ctx: Ctx, wb: RwSignal<WorkbenchState>) -> impl IntoView {
    let tabs = move || {
        let ids = wb.with(|w| w.open_tabs.clone());
        ctx.state.with(|s| {
            ids.into_iter()
                .filter_map(|id| s.sessions.iter().find(|info| info.id == id).cloned())
                .collect::<Vec<_>>()
        })
    };
    let active_id = move || ctx.state.with(|s| s.open.clone());
    view! {
        <div class="wb-tabs" role="tablist" aria-label="Open conversations">
            <button
                type="button"
                class="wb-tab wb-tab-draft"
                role="tab"
                aria-selected=move || active_id().is_none().to_string()
                on:click=move |_| ctx.state.update(|s| s.open = None)
            >
                {ico::icon(ico::EDIT_NEW, 13)}
                <span>"New Conversation"</span>
            </button>
            <For
                each=tabs
                key=|info| info.id.clone()
                children=move |info| {
                    let id = info.id.clone();
                    let close_id = info.id.clone();
                    let sel_id = info.id.clone();
                    let open_id = info.id.clone();
                    let title = if info.title.trim().is_empty() {
                        info.agent_id.to_string()
                    } else {
                        info.title.clone()
                    };
                    let dot = status_dot_class(&info.state);
                    view! {
                        <div class="wb-tab-wrap" attr:data-active=move || (active_id().as_ref() == Some(&id)).to_string()>
                            <button
                                type="button"
                                class="wb-tab"
                                role="tab"
                                aria-selected=move || (active_id().as_ref() == Some(&sel_id)).to_string()
                                on:click=move |_| open(ctx, open_id.clone())
                            >
                                <span class=format!("wb-dot {dot}") aria-hidden="true"></span>
                                <span class="wb-tab-title">{title}</span>
                            </button>
                            <button
                                type="button"
                                class="wb-tab-close"
                                aria-label="Close tab"
                                on:click=move |ev| {
                                    ev.stop_propagation();
                                    let next = wb.try_update(|w| w.close_tab(&close_id)).flatten();
                                    if active_id().as_ref() == Some(&close_id) {
                                        ctx.state.update(|s| s.open = next);
                                    }
                                }
                            >
                                {ico::icon(ico::CLOSE, 12)}
                            </button>
                        </div>
                    }
                }
            />
            <button
                type="button"
                class="wb-mini-btn wb-tab-add"
                title="New conversation (⌘T)"
                aria-label="New conversation"
                on:click=move |_| ctx.state.update(|s| s.open = None)
            >
                {ico::icon(ico::PLUS, 13)}
            </button>
        </div>
    }
}

#[component]
fn ChromeActions(ctx: Ctx, wb: RwSignal<WorkbenchState>) -> impl IntoView {
    let panel = move || ctx.state.with(|s| s.panel);
    view! {
        <div class="wb-chrome-right">
            <button
                type="button"
                class="wb-icon-btn"
                title="Toggle terminal (Ctrl/Cmd+J)"
                aria-label="Toggle terminal"
                aria-pressed=move || wb.with(|w| w.terminal_open).to_string()
                on:click=move |_| wb.update(|w| w.terminal_open = !w.terminal_open)
            >
                {ico::icon(ico::TERMINAL, 16)}
            </button>
            <button
                type="button"
                class="wb-icon-btn"
                title="Toggle side panel (Ctrl/Cmd+E)"
                aria-label="Toggle side panel"
                aria-pressed=move || wb.with(|w| w.inspector_open).to_string()
                on:click=move |_| wb.update(|w| w.inspector_open = !w.inspector_open)
            >
                {ico::icon(ico::PANEL_RIGHT, 16)}
            </button>
            <button
                type="button"
                class="wb-icon-btn"
                title="Split workspace layout"
                aria-label="Split workspace layout"
                aria-pressed=move || (panel() == Panel::Layout).to_string()
                on:click=move |_| {
                    ctx.state.update(|s| {
                        s.panel = if s.panel == Panel::Layout { Panel::Sessions } else { Panel::Layout };
                    });
                }
            >
                {ico::icon(ico::LAYOUT, 16)}
            </button>
            <button
                type="button"
                class="wb-icon-btn"
                title="Settings"
                aria-label="Settings"
                aria-pressed=move || (panel() == Panel::Settings).to_string()
                on:click=move |_| {
                    ctx.state.update(|s| {
                        s.panel = if s.panel == Panel::Settings { Panel::Sessions } else { Panel::Settings };
                    });
                }
            >
                {ico::icon(ico::SETTINGS, 16)}
            </button>
        </div>
    }
}

/// Bottom 26px status bar: connection indicator, conversation count (opens Usage), quick tool toggles & alerts.
#[component]
pub fn StatusBar(ctx: Ctx) -> impl IntoView {
    crate::desktop::load_status(ctx);
    let conv_count = move || ctx.state.with(|s| s.sessions.len());
    let attention = move || ctx.state.with(AppState::attention_count);
    let active_running = move || {
        ctx.state.with(|s| {
            s.sessions
                .iter()
                .filter(|i| matches!(i.state, SessionState::Running | SessionState::Starting))
                .count()
        })
    };
    let desktop_visible = move || {
        ctx.state.with(|s| {
            crate::desktop::pane_state(s.desktop.status.as_ref()) == crate::desktop::PaneState::Live
        })
    };

    view! {
        <footer class="wb-statusbar">
            <div class="wb-status-left">
                <span class="wb-status-item wb-status-live">
                    <span class="wb-dot dot-idle" aria-hidden="true"></span>
                    "Dirigent"
                </span>
                <button
                    type="button"
                    class="wb-status-btn"
                    title="Open token usage & cost breakdown"
                    on:click=move |_| ctx.state.update(|s| s.panel = Panel::Usage)
                >
                    {ico::icon(ico::CHART, 12)}
                    <span>{move || format!("{} conversations", conv_count())}</span>
                </button>
                <Show when=move || { active_running() > 0 }>
                    <span class="wb-status-item">{move || format!("{} running", active_running())}</span>
                </Show>
            </div>
            <div class="wb-status-right">
                <button type="button" class="wb-status-btn" on:click=move |_| ctx.state.update(|s| s.panel = Panel::History)>
                    "History"
                </button>
                <button type="button" class="wb-status-btn" on:click=move |_| ctx.state.update(|s| s.panel = Panel::Browser)>
                    "Browser"
                </button>
                <Show when=desktop_visible>
                    <button type="button" class="wb-status-btn" on:click=move |_| ctx.state.update(|s| s.panel = Panel::Desktop)>
                        "Desktop"
                    </button>
                </Show>
                <button type="button" class="wb-status-btn" on:click=move |_| ctx.state.update(|s| s.panel = Panel::Logs)>
                    "Logs"
                </button>
                <button
                    type="button"
                    class="wb-status-btn"
                    data-alert=move || (attention() > 0).to_string()
                    on:click=move |_| ctx.state.update(|s| s.panel = Panel::Activity)
                >
                    <span>{move || if attention() > 0 { format!("Alerts ({})", attention()) } else { "Alerts".to_owned() }}</span>
                </button>
            </div>
        </footer>
    }
}
