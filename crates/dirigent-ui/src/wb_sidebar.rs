//! Codeg-style left sidebar: action links, collapsible project folders, status dots, session menus and roster.

use dirigent_types::{ProjectId, SessionId, SessionInfo};
use leptos::prelude::*;

use crate::act_sessions::{archive, delete, load_archived, rename, restore, resume};
use crate::actions::open;
use crate::app::Ctx;
use crate::roster::Roster;
use crate::sidebar_sessions::{
    DELETE_QUESTION, DeleteDialog, DeleteStep, Group, GroupKey, MenuItem, archive_disabled_reason,
    group_sessions, menu_items, step_delete, validate_title,
};
use crate::state::{AppState, Panel};
use crate::wb_icons as ico;
use crate::wb_state::{WorkbenchState, status_dot_class};

fn menu_label(item: MenuItem) -> &'static str {
    match item {
        MenuItem::Rename => "Rename",
        MenuItem::Archive => "Archive",
        MenuItem::Restore => "Restore",
        MenuItem::Resume => "Resume",
        MenuItem::Delete => "Delete",
    }
}

/// Collapsible Codeg-style sidebar with action rows and grouped conversation folders.
#[component]
pub fn WbSidebar(ctx: Ctx) -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let has_roster = move || ctx.state.with(|s| s.catalog.roster.values().any(|v| !v.is_empty()));
    let show_archived = move || ctx.state.with(|s| s.show_archived);
    let menu_open: RwSignal<Option<SessionId>> = RwSignal::new(None);
    let renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>> = RwSignal::new(None);
    let dialog: RwSignal<DeleteDialog> = RwSignal::new(DeleteDialog::Closed);
    let all_collapsed = move || wb.with(|w| !w.collapsed_folders.is_empty());

    let toggle_all_folders = move |_| {
        let keys: Vec<String> = ctx.state.with(|s| {
            let mut all = s.sessions.clone();
            all.extend(s.archived.iter().cloned());
            group_sessions(&all, &s.projects, s.show_archived)
                .into_iter()
                .map(|g| format!("{:?}", g.key))
                .collect()
        });
        wb.update(|w| {
            if w.collapsed_folders.is_empty() {
                w.collapsed_folders.extend(keys);
            } else {
                w.collapsed_folders.clear();
            }
        });
    };

    let locate_active = move |_| {
        if let Some(open_id) = ctx.state.with(|s| s.open.clone()) {
            wb.update(|w| {
                w.collapsed_folders.clear();
                w.ensure_tab(&open_id);
            });
            ctx.state.update(|s| s.panel = Panel::Sessions);
        }
    };

    view! {
        <aside class="wb-sidebar" aria-label="Workspace navigation and conversations">
            <SidebarActions ctx=ctx wb=wb />
            <div class="wb-sidebar-section-head">
                <span>"Folders"</span>
                <div class="wb-sidebar-tools">
                    <button
                        type="button"
                        class="wb-mini-btn"
                        title="Locate active conversation"
                        aria-label="Locate active conversation"
                        on:click=locate_active
                    >
                        {ico::icon(ico::LOCATE, 12)}
                    </button>
                    <button
                        type="button"
                        class="wb-mini-btn"
                        title="Expand or collapse all folders"
                        aria-label="Expand or collapse all folders"
                        on:click=toggle_all_folders
                    >
                        {move || if all_collapsed() { ico::icon(ico::EXPAND_ALL, 12) } else { ico::icon(ico::COLLAPSE_ALL, 12) }}
                    </button>
                    <button
                        type="button"
                        class="wb-mini-btn"
                        title="Manage projects"
                        aria-label="Manage projects"
                        on:click=move |_| ctx.state.update(|s| s.panel = Panel::Projects)
                    >
                        {ico::icon(ico::PLUS, 13)}
                    </button>
                </div>
            </div>
            <SidebarFolders ctx=ctx wb=wb menu_open=menu_open renaming=renaming dialog=dialog />
            <div class="wb-sidebar-foot">
                <button
                    type="button"
                    class="wb-foot-btn"
                    aria-pressed=move || show_archived().to_string()
                    on:click=move |_| {
                        let next = !show_archived();
                        ctx.state.update(|s| s.show_archived = next);
                        if next {
                            load_archived(ctx);
                        }
                    }
                >
                    {move || if show_archived() { "Hide archived" } else { "Show archived" }}
                </button>
                <Show when=has_roster>
                    <Roster ctx=ctx />
                </Show>
            </div>
            {move || delete_modal(ctx, dialog)}
        </aside>
    }
}

#[component]
fn SidebarActions(ctx: Ctx, wb: RwSignal<WorkbenchState>) -> impl IntoView {
    let panel = move || ctx.state.with(|s| s.panel);
    let attention = move || ctx.state.with(AppState::attention_count);
    let open_tasks = move || ctx.state.with(|s| s.tasks.tasks().len());
    let nav_btn = move |target: Panel, label: &'static str, icon_paths: &'static str| {
        view! {
            <button
                type="button"
                class="wb-nav-row"
                aria-current=move || if panel() == target { "page" } else { "false" }
                on:click=move |_| ctx.state.update(|s| s.panel = target)
            >
                {ico::icon(icon_paths, 15)}
                <span class="wb-nav-text">{label}</span>
            </button>
        }
    };
    view! {
        <div class="wb-sidebar-actions">
            <button
                type="button"
                class="wb-nav-row wb-nav-primary"
                title="New chat (⌘T)"
                on:click=move |_| {
                    ctx.state.update(|s| {
                        s.panel = Panel::Sessions;
                        s.open = None;
                    });
                }
            >
                {ico::icon(ico::EDIT_NEW, 15)}
                <span class="wb-nav-text">"New chat"</span>
            </button>
            <button
                type="button"
                class="wb-nav-row"
                title="Search workspace (⌘K)"
                on:click=move |_| wb.update(|w| w.search_open = true)
            >
                {ico::icon(ico::SEARCH, 15)}
                <span class="wb-nav-text">"Search"</span>
            </button>
            {nav_btn(Panel::Schedules, "Automations", ico::ZAP)}
            <button
                type="button"
                class="wb-nav-row"
                aria-current=move || if panel() == Panel::Tasks { "page" } else { "false" }
                on:click=move |_| ctx.state.update(|s| s.panel = Panel::Tasks)
            >
                {ico::icon(ico::CHECK_SQ, 15)}
                <span class="wb-nav-text">"To-dos"</span>
                <Show when=move || { open_tasks() > 0 || attention() > 0 }>
                    <span class="wb-count-pill">
                        {move || if open_tasks() > 0 { open_tasks() } else { attention() }}
                    </span>
                </Show>
            </button>
            {nav_btn(Panel::Forge, "Repository", ico::GIT_BRANCH)}
            {nav_btn(Panel::Canvas, "Infinite Canvas", ico::CANVAS)}
            {nav_btn(Panel::Agents, "Agents & Skills", ico::BOT)}
            {nav_btn(Panel::Usage, "Token Usage", ico::CHART)}
        </div>
    }
}

#[component]
fn SidebarFolders(
    ctx: Ctx,
    wb: RwSignal<WorkbenchState>,
    menu_open: RwSignal<Option<SessionId>>,
    renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>>,
    dialog: RwSignal<DeleteDialog>,
) -> impl IntoView {
    let groups = move || {
        ctx.state.with(|s| {
            let mut all = s.sessions.clone();
            all.extend(s.archived.iter().cloned());
            group_sessions(&all, &s.projects, s.show_archived)
        })
    };
    view! {
        <div class="wb-folders">
            <For
                each=groups
                key=|g: &Group| g.title.clone()
                children=move |group: Group| {
                    let key = group.key.clone();
                    let heading = group.title.clone();
                    let folder_id = format!("{:?}", group.key);
                    let folder_id_click = folder_id.clone();
                    let project_for_new: Option<ProjectId> = match &group.key {
                        GroupKey::Project(pid) => Some(pid.clone()),
                        _ => None,
                    };
                    let collapsed = Signal::derive(move || wb.with(|w| w.collapsed_folders.contains(&folder_id)));
                    let key_count = key.clone();
                    let count_live = move || {
                        groups().into_iter().find(|g| g.key == key_count).map_or(0, |g| g.sessions.len())
                    };
                    view! {
                        <section class="wb-folder">
                            <div class="wb-folder-head">
                                <button
                                    type="button"
                                    class="wb-folder-toggle"
                                    aria-expanded=move || (!collapsed.get()).to_string()
                                    on:click=move |_| wb.update(|w| w.toggle_folder(&folder_id_click))
                                >
                                    <span class="wb-chevron" class:rotated=move || !collapsed.get()>
                                        {ico::icon(ico::CHEVRON_R, 12)}
                                    </span>
                                    {ico::icon(ico::FOLDER, 14)}
                                    <span class="wb-folder-name">{heading}</span>
                                    <span class="wb-count-pill">{count_live}</span>
                                </button>
                                {project_for_new.map(|pid| {
                                    view! {
                                        <button
                                            type="button"
                                            class="wb-mini-btn wb-folder-add"
                                            title="New chat in this project"
                                            on:click=move |_| {
                                                wb.update(|w| w.draft_project = Some(pid.clone()));
                                                ctx.state.update(|s| {
                                                    s.panel = Panel::Sessions;
                                                    s.open = None;
                                                });
                                            }
                                        >
                                            {ico::icon(ico::PLUS, 12)}
                                        </button>
                                    }
                                })}
                            </div>
                            <Show when=move || !collapsed.get()>
                                <ul class="wb-thread-list">
                                    <For
                                        each={
                                            let key = key.clone();
                                            move || {
                                                groups()
                                                    .into_iter()
                                                    .find(|g| g.key == key)
                                                    .map_or_else(Vec::new, |g| g.sessions)
                                            }
                                        }
                                        key=|s| s.id.clone()
                                        children=move |session| {
                                            thread_row(ctx, wb, &session, menu_open, renaming, dialog)
                                        }
                                    />
                                </ul>
                            </Show>
                        </section>
                    }
                }
            />
        </div>
    }
}

fn thread_row(
    ctx: Ctx,
    wb: RwSignal<WorkbenchState>,
    session: &SessionInfo,
    menu_open: RwSignal<Option<SessionId>>,
    renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>>,
    dialog: RwSignal<DeleteDialog>,
) -> impl IntoView + use<> {
    let id = session.id.clone();
    let open_id = session.id.clone();
    let menu_exp_id = session.id.clone();
    let menu_id = session.id.clone();
    let rename_id = session.id.clone();
    let menu_when_id = session.id.clone();
    let title =
        if session.title.trim().is_empty() { session.agent_id.to_string() } else { session.title.clone() };
    let dot = status_dot_class(&session.state);
    let info_menu = session.clone();
    let is_renaming = {
        let id = id.clone();
        move || renaming.with(|r| r.as_ref().is_some_and(|(sid, _, _)| sid == &id))
    };

    view! {
        <li class="wb-thread-item">
            <Show
                when=is_renaming
                fallback={
                    let id_cur = id.clone();
                    let title = title.clone();
                    let agent = session.agent_id.to_string();
                    view! {
                        <div class="wb-thread-row">
                            <button
                                type="button"
                                class="wb-thread-btn"
                                aria-current=move || {
                                    ctx.state.with(|s| {
                                        if s.panel == Panel::Sessions && s.open.as_ref() == Some(&id_cur) {
                                            "true"
                                        } else {
                                            "false"
                                        }
                                    })
                                }
                                on:click=move |_| {
                                    wb.update(|w| w.ensure_tab(&open_id));
                                    ctx.state.update(|s| s.panel = Panel::Sessions);
                                    open(ctx, open_id.clone());
                                }
                            >
                                <span class=format!("wb-dot {dot}") aria-hidden="true"></span>
                                <span class="wb-thread-title">{title}</span>
                                <span class="wb-thread-agent">{agent}</span>
                            </button>
                            <button
                                type="button"
                                class="wb-mini-btn wb-thread-more"
                                aria-label="Session actions"
                                aria-expanded=move || menu_open.with(|m| m.as_ref() == Some(&menu_exp_id)).to_string()
                                on:click=move |ev| {
                                    ev.stop_propagation();
                                    menu_open.update(|m| {
                                        if m.as_ref() == Some(&menu_id) { *m = None; } else { *m = Some(menu_id.clone()); }
                                    });
                                }
                            >
                                "⋯"
                            </button>
                        </div>
                    }
                }
            >
                <form
                    class="wb-rename-form"
                    on:submit={
                        let id = rename_id.clone();
                        move |ev| {
                            ev.prevent_default();
                            if let Some((_, draft, _)) = renaming.get_untracked() {
                                match validate_title(&draft) {
                                    Ok(clean) => {
                                        rename(ctx, id.clone(), clean);
                                        renaming.set(None);
                                    }
                                    Err(err) => renaming.update(|r| {
                                        if let Some(entry) = r { entry.2 = Some(err.message()); }
                                    }),
                                }
                            }
                        }
                    }
                >
                    <input
                        type="text"
                        aria-label="New session title"
                        prop:value=move || renaming.with(|r| r.as_ref().map_or_else(String::new, |(_, v, _)| v.clone()))
                        on:input=move |ev| {
                            let v = event_target_value(&ev);
                            renaming.update(|r| {
                                if let Some(entry) = r {
                                    entry.1 = v;
                                    entry.2 = None;
                                }
                            });
                        }
                    />
                    <button type="submit" class="wb-mini-btn">"OK"</button>
                    <button type="button" class="wb-mini-btn" on:click=move |_| renaming.set(None)>"×"</button>
                </form>
            </Show>

            <Show when={
                let id = menu_when_id.clone();
                move || menu_open.with(|m| m.as_ref() == Some(&id))
            }>
                <ul class="wb-row-menu" role="menu">
                    {menu_items(&info_menu).into_iter().map(|item| {
                        let sid = info_menu.id.clone();
                        let title = info_menu.title.clone();
                        let disabled = item == MenuItem::Archive && archive_disabled_reason(&info_menu).is_some();
                        view! {
                            <li role="none">
                                <button
                                    type="button"
                                    role="menuitem"
                                    disabled=disabled
                                    on:click=move |_| {
                                        menu_open.set(None);
                                        match item {
                                            MenuItem::Rename => renaming.set(Some((sid.clone(), title.clone(), None))),
                                            MenuItem::Archive => archive(ctx, sid.clone()),
                                            MenuItem::Restore => restore(ctx, sid.clone()),
                                            MenuItem::Resume => resume(ctx, sid.clone()),
                                            MenuItem::Delete => {
                                                dialog.update(|d| *d = step_delete(d.clone(), DeleteStep::Ask(sid.clone())).0);
                                            }
                                        }
                                    }
                                >
                                    {menu_label(item)}
                                </button>
                            </li>
                        }
                    }).collect_view()}
                </ul>
            </Show>
        </li>
    }
}

fn delete_modal(ctx: Ctx, dialog: RwSignal<DeleteDialog>) -> impl IntoView {
    move || match dialog.get() {
        DeleteDialog::Closed => None,
        DeleteDialog::Confirming(id) => {
            let title = ctx.state.with(|s| {
                s.sessions
                    .iter()
                    .chain(s.archived.iter())
                    .find(|i| i.id == id)
                    .map_or_else(|| id.to_string(), |i| i.title.clone())
            });
            Some(view! {
                <div class="dialog-backdrop" role="presentation">
                    <div class="dialog" role="alertdialog" aria-modal="true" aria-label="Delete session">
                        <p class="dialog-title">{title}</p>
                        <p>{DELETE_QUESTION}</p>
                        <div class="dialog-actions">
                            <button type="button" on:click=move |_| {
                                dialog.update(|d| *d = step_delete(d.clone(), DeleteStep::Cancel).0);
                            }>"Cancel"</button>
                            <button type="button" class="btn-reject" on:click=move |_| {
                                let mut confirmed = None;
                                dialog.update(|d| {
                                    let (next, sid) = step_delete(d.clone(), DeleteStep::Confirm);
                                    *d = next;
                                    confirmed = sid;
                                });
                                if let Some(sid) = confirmed {
                                    delete(ctx, sid);
                                }
                            }>"Delete"</button>
                        </div>
                    </div>
                </div>
            })
        }
    }
}
