//! Codeg-style right auxiliary side panel with its vertical icon rail, session details, live plan bar,
//! message navigation and embedded Files / Changes / Logs / Tasks / Forge / Schedules views.

use dirigent_types::{PlanEntry, PlanEntryStatus, TranscriptItem};
use leptos::prelude::*;

use crate::app::Ctx;
use crate::checkpoints::CheckpointsSection;
use crate::files::FilesBrowser;
use crate::forge::ForgePane;
use crate::git::GitPanel;
use crate::history::view::HistoryPage;
use crate::layout::host_panels::files_project;
use crate::logs::view::LogsPanel;
use crate::panel_activity::ActivityPanel;
use crate::schedules::SchedulesPanel;
use crate::tasks::TasksPage;
use crate::wb_icons as ico;
use crate::wb_state::{InspectorTab, WorkbenchState, status_dot_class, status_label};

fn jump_to_row(index: usize) {
    let sel = format!(".transcript .row[data-index='{index}']");
    if let Ok(Some(el)) = document().query_selector(&sel) {
        el.scroll_into_view();
    }
}

fn copy_text(text: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.navigator().clipboard().write_text(text);
    }
}

/// Right side panel + icon rail. Clicking the currently active rail button collapses the panel, matching Codeg.
#[component]
pub fn RightInspector(ctx: Ctx) -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let open = move || wb.with(|w| w.inspector_open);
    let tab = move || wb.with(|w| w.inspector_tab);

    let rail_btn = move |target: InspectorTab, icon_paths: &'static str| {
        let label = target.label();
        view! {
            <button
                type="button"
                class="wb-rail-btn"
                title=label
                aria-label=label
                aria-pressed=move || (open() && tab() == target).to_string()
                on:click=move |_| {
                    wb.update(|w| {
                        if w.inspector_open && w.inspector_tab == target {
                            w.inspector_open = false;
                        } else {
                            w.inspector_tab = target;
                            w.inspector_open = true;
                        }
                    });
                }
            >
                {ico::icon(icon_paths, 16)}
            </button>
        }
    };

    view! {
        <aside class="wb-inspector-wrap" aria-label="Workspace inspector">
            <Show when=open>
                <div class="wb-inspector-body">
                    <header class="wb-inspector-head">
                        <span class="wb-inspector-title">{move || tab().label()}</span>
                        <div class="wb-inspector-head-actions">
                            {move || tab().full_panel().map(|target| {
                                view! {
                                    <button
                                        type="button"
                                        class="wb-mini-btn"
                                        title="Open full page"
                                        on:click=move |_| ctx.state.update(|s| s.panel = target)
                                    >
                                        "Expand"
                                    </button>
                                }
                            })}
                            <button
                                type="button"
                                class="wb-mini-btn"
                                aria-label="Close side panel"
                                on:click=move |_| wb.update(|w| w.inspector_open = false)
                            >
                                {ico::icon(ico::CLOSE, 13)}
                            </button>
                        </div>
                    </header>
                    <div class="wb-inspector-scroll">
                        {move || match tab() {
                            InspectorTab::Details => view! { <SessionDetailsTab ctx=ctx /> }.into_any(),
                            InspectorTab::Files => view! { <FilesTab ctx=ctx /> }.into_any(),
                            InspectorTab::Changes => view! { <GitPanel ctx=ctx /> }.into_any(),
                            InspectorTab::History => view! { <HistoryPage ctx=ctx /> }.into_any(),
                            InspectorTab::Logs => view! { <LogsPanel ctx=ctx /> }.into_any(),
                            InspectorTab::Tasks => view! { <TasksPage ctx=ctx /> }.into_any(),
                            InspectorTab::Forge => view! { <ForgePane ctx=ctx /> }.into_any(),
                            InspectorTab::Schedules => view! { <SchedulesPanel ctx=ctx /> }.into_any(),
                            InspectorTab::Activity => view! { <ActivityPanel ctx=ctx /> }.into_any(),
                        }}
                    </div>
                </div>
            </Show>

            <nav class="wb-rail" aria-label="Side panel tabs">
                {rail_btn(InspectorTab::Details, ico::DETAILS)}
                {rail_btn(InspectorTab::Files, ico::FILES)}
                {rail_btn(InspectorTab::Changes, ico::GIT_BRANCH)}
                {rail_btn(InspectorTab::History, ico::HISTORY)}
                {rail_btn(InspectorTab::Logs, ico::LOGS)}
                {rail_btn(InspectorTab::Tasks, ico::CHECK_SQ)}
                {rail_btn(InspectorTab::Forge, ico::FORGE)}
                {rail_btn(InspectorTab::Schedules, ico::ZAP)}
                {rail_btn(InspectorTab::Activity, ico::BELL)}
            </nav>
        </aside>
    }
}

#[component]
fn FilesTab(ctx: Ctx) -> impl IntoView {
    let project = Memo::new(move |_| ctx.state.with(files_project));
    view! {
        {move || match project.get() {
            Some(root) => view! { <FilesBrowser root=root /> }.into_any(),
            None => view! { <p class="muted wb-empty-note">"Add or select a project to browse its files."</p> }.into_any(),
        }}
    }
}

#[component]
fn SessionDetailsTab(ctx: Ctx) -> impl IntoView {
    let summary = move || {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            let info = s.sessions.iter().find(|i| &i.id == id)?.clone();
            let project = info
                .project_id
                .as_ref()
                .and_then(|pid| s.projects.iter().find(|p| &p.id == pid))
                .map(|p| p.name.clone());
            Some((info, project))
        })
    };

    let latest_plan = move || -> Vec<PlanEntry> {
        ctx.state.with(|s| {
            let Some(id) = s.open.as_ref() else { return Vec::new() };
            let Some(tv) = s.transcripts.get(id) else { return Vec::new() };
            tv.transcript
                .items
                .iter()
                .rev()
                .find_map(|item| match item {
                    TranscriptItem::Plan { entries } => Some(entries.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        })
    };

    let message_nav = move || -> Vec<(usize, String)> {
        ctx.state.with(|s| {
            let Some(id) = s.open.as_ref() else { return Vec::new() };
            let Some(tv) = s.transcripts.get(id) else { return Vec::new() };
            tv.transcript
                .items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| match item {
                    TranscriptItem::UserMessage { text, .. } => {
                        let first_line = text.lines().next().unwrap_or("").trim().to_owned();
                        Some((
                            idx,
                            if first_line.is_empty() { "(Attachment)".to_owned() } else { first_line },
                        ))
                    }
                    _ => None,
                })
                .collect()
        })
    };

    view! {
        <div class="wb-details">
            {move || match summary() {
                None => {
                    let ready = ctx.state.with(|s| {
                        s.agents.iter().filter(|a| a.available).map(|a| a.name.clone()).collect::<Vec<_>>()
                    });
                    view! {
                        <div class="wb-detail-card">
                            <p class="wb-detail-heading">"Draft conversation"</p>
                            <p class="muted">"Pick an agent and send your first message, or choose a session from the sidebar."</p>
                        </div>
                        <section class="wb-detail-section">
                            <div class="wb-section-bar">
                                <span>"Ready agents"</span>
                                <span class="wb-count-pill">{ready.len()}</span>
                            </div>
                            <div class="wb-ready-pills">
                                {ready.into_iter().map(|name| view! { <span class="chip" data-ready="true">{name}</span> }).collect_view()}
                            </div>
                        </section>
                        <section class="wb-detail-section">
                            <div class="wb-section-bar"><span>"Shortcuts"</span></div>
                            <ul class="wb-shortcut-list">
                                <li class="wb-shortcut-row"><span>"Search & jump"</span><kbd class="wb-kbd">"⌘K"</kbd></li>
                                <li class="wb-shortcut-row"><span>"New chat"</span><kbd class="wb-kbd">"⌘T"</kbd></li>
                                <li class="wb-shortcut-row"><span>"Toggle terminal"</span><kbd class="wb-kbd">"⌘J"</kbd></li>
                                <li class="wb-shortcut-row"><span>"Toggle side panel"</span><kbd class="wb-kbd">"⌘E"</kbd></li>
                                <li class="wb-shortcut-row"><span>"Toggle sidebar"</span><kbd class="wb-kbd">"⌘B"</kbd></li>
                            </ul>
                        </section>
                    }
                    .into_any()
                }
                Some((info, project)) => {
                    let dot = status_dot_class(&info.state);
                    let st_label = status_label(&info.state);
                    let title = if info.title.trim().is_empty() { "Untitled conversation".to_owned() } else { info.title.clone() };
                    let sid = info.id.to_string();
                    let sid_copy = sid.clone();
                    let short_id = sid.chars().take(12).collect::<String>();
                    let agent = info.agent_id.to_string();
                    let proj = project.unwrap_or_else(|| "Chat mode".to_owned());
                    let copied = RwSignal::new(false);
                    view! {
                        <div class="wb-detail-card">
                            <div class="wb-detail-top">
                                <span class=format!("wb-dot {dot}") aria-hidden="true"></span>
                                <span class="wb-detail-heading">{title}</span>
                                <span class="wb-count-pill">{st_label}</span>
                            </div>
                            <p class="wb-detail-agent">{agent}</p>
                            <dl class="wb-prop-grid">
                                <div><dt>"Workspace"</dt><dd>{proj}</dd></div>
                                <div>
                                    <dt>"Session"</dt>
                                    <dd class="wb-copy-row" title=sid>
                                        <span>{short_id}</span>
                                        <button
                                            type="button"
                                            class="wb-mini-btn wb-copy-btn"
                                            title="Copy session ID"
                                            aria-label="Copy session ID"
                                            on:click=move |_| {
                                                copy_text(&sid_copy);
                                                copied.set(true);
                                            }
                                        >
                                            {move || if copied.get() { ico::icon(ico::CHECK, 11) } else { ico::icon(ico::COPY, 11) }}
                                        </button>
                                    </dd>
                                </div>
                            </dl>
                        </div>
                    }
                    .into_any()
                }
            }}

            <CheckpointsSection ctx=ctx />

            <Show when=move || !latest_plan().is_empty()>
                <section class="wb-detail-section">
                    <div class="wb-section-bar">
                        <span>"Agent plan"</span>
                        <span class="wb-count-pill">
                            {move || {
                                let entries = latest_plan();
                                let done = entries.iter().filter(|e| e.status == PlanEntryStatus::Completed).count();
                                format!("{done}/{}", entries.len())
                            }}
                        </span>
                    </div>
                    <div class="wb-plan-segments" aria-hidden="true">
                        {move || latest_plan().into_iter().map(|e| {
                            let cls = match e.status {
                                PlanEntryStatus::Completed => "seg-done",
                                PlanEntryStatus::InProgress => "seg-run",
                                PlanEntryStatus::Pending => "seg-todo",
                            };
                            view! { <span class=cls></span> }
                        }).collect_view()}
                    </div>
                    <ul class="wb-plan-list">
                        {move || latest_plan().into_iter().map(|e| {
                            let cls = match e.status {
                                PlanEntryStatus::Completed => "plan-done",
                                PlanEntryStatus::InProgress => "plan-run",
                                PlanEntryStatus::Pending => "plan-todo",
                            };
                            view! { <li class=cls>{e.content}</li> }
                        }).collect_view()}
                    </ul>
                </section>
            </Show>

            <Show when=move || !message_nav().is_empty()>
                <section class="wb-detail-section">
                    <div class="wb-section-bar">
                        <span>"Messages"</span>
                        <div class="wb-section-bar-right">
                            <button
                                type="button"
                                class="wb-mini-btn wb-jump-latest"
                                title="Jump to latest message"
                                on:click=move |_| {
                                    if let Some((last_idx, _)) = message_nav().last() {
                                        jump_to_row(*last_idx);
                                    }
                                }
                            >
                                "Latest"
                            </button>
                            <span class="wb-count-pill">{move || message_nav().len()}</span>
                        </div>
                    </div>
                    <ol class="wb-msg-nav">
                        {move || message_nav().into_iter().enumerate().map(|(num, (row_idx, line))| {
                            view! {
                                <li>
                                    <button type="button" class="wb-msg-nav-btn" on:click=move |_| jump_to_row(row_idx)>
                                        <span class="wb-msg-idx">{format!("#{}", num + 1)}</span>
                                        <span class="wb-msg-preview">{line}</span>
                                    </button>
                                </li>
                            }
                        }).collect_view()}
                    </ol>
                </section>
            </Show>
        </div>
    }
}
