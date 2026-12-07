//! Sidebar: agents with a "New session" button, then the sessions grouped by project, with the per-session menu,
//! inline rename, delete confirmation and the archived list.

use std::time::Duration;

use dirigent_types::{AgentId, ProjectId, SessionId, SessionInfo};
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::act_sessions::{archive, delete, load_archived, rename, restore, resume};
use crate::actions::{create_session, open};
use crate::app::Ctx;
use crate::sidebar_sessions::{
    DELETE_DIALOG_BUTTONS, DELETE_QUESTION, DeleteDialog, DeleteStep, Group, MenuItem,
    archive_disabled_reason, create_request, focus_cycle, group_sessions, menu_button_id, menu_item_id,
    menu_items, new_session_defaults, next_menu_index, state_badge, step_delete, validate_title,
};

/// Moves keyboard focus to the element with `id`, when it exists.
fn focus_by_id(id: &str) {
    let Some(element) = document().get_element_by_id(id) else {
        return;
    };
    if let Ok(html) = element.dyn_into::<web_sys::HtmlElement>() {
        let _ = html.focus();
    }
}

/// Tab or Shift+Tab inside the delete dialog: moves between its buttons and wraps at both ends.
fn trap_tab(backwards: bool) {
    let active = document().active_element().map(|el| el.id());
    let current = DELETE_DIALOG_BUTTONS.iter().position(|b| active.as_deref() == Some(*b)).unwrap_or(0);
    let next = focus_cycle(current, DELETE_DIALOG_BUTTONS.len(), backwards);
    focus_by_id(DELETE_DIALOG_BUTTONS[next]);
}

/// Label for a menu entry.
fn item_label(item: MenuItem) -> &'static str {
    match item {
        MenuItem::Rename => "Rename",
        MenuItem::Archive => "Archive",
        MenuItem::Restore => "Restore",
        MenuItem::Resume => "Resume",
        MenuItem::Delete => "Delete",
    }
}

/// Sidebar with agents and sessions. The new-session form picks the agent and project, preset from the settings.
#[component]
pub fn Sidebar(ctx: Ctx) -> impl IntoView {
    let agent_choice: RwSignal<Option<AgentId>> = RwSignal::new(None);
    let project_choice: RwSignal<Option<ProjectId>> = RwSignal::new(None);
    let defaults_applied: RwSignal<bool> = RwSignal::new(false);
    // Preset the selects once, when the bootstrap has delivered the agents and settings.
    Effect::new(move |_| {
        let ready = ctx.state.with(|s| !s.agents.is_empty());
        if ready && !defaults_applied.get_untracked() {
            let defaults = ctx
                .state
                .with_untracked(|s| new_session_defaults(&s.settings.general, &s.agents, &s.projects));
            agent_choice.set(defaults.agent);
            project_choice.set(defaults.project);
            defaults_applied.set(true);
        }
    });
    let agents = move || ctx.state.with(|s| s.agents.clone());
    let projects = move || ctx.state.with(|s| s.projects.clone());
    let submit_new = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if let Some(agent) = agent_choice.get_untracked() {
            create_session(ctx, create_request(agent, project_choice.get_untracked()));
        }
    };

    view! {
        <aside class="sidebar" aria-label="Agents and sessions">
            <h2>"New session"</h2>
            <form class="new-session" on:submit=submit_new>
                <label>
                    "Agent"
                    <select
                        prop:value=move || agent_choice.get().map_or_else(String::new, |id| id.to_string())
                        on:change=move |ev| agent_choice.set(Some(AgentId::new(event_target_value(&ev))))
                    >
                        <For
                            each=agents
                            key=|agent| agent.id.clone()
                            children=move |agent| {
                                let value = agent.id.to_string();
                                view! {
                                    <option value=value disabled=!agent.available>{agent.name.clone()}</option>
                                }
                            }
                        />
                    </select>
                </label>
                <label>
                    "Project"
                    <select
                        prop:value=move || project_choice.get().map_or_else(String::new, |id| id.to_string())
                        on:change=move |ev| {
                            let value = event_target_value(&ev);
                            project_choice.set((!value.is_empty()).then(|| ProjectId::new(value)));
                        }
                    >
                        <option value="">"No project"</option>
                        <For
                            each=projects
                            key=|project| project.id.clone()
                            children=move |project| {
                                let value = project.id.to_string();
                                view! { <option value=value>{project.name.clone()}</option> }
                            }
                        />
                    </select>
                </label>
                <button type="submit" disabled=move || agent_choice.get().is_none()>"Create session"</button>
            </form>
            <SessionList ctx=ctx />
        </aside>
    }
}

/// The sessions list, grouped. Each row opens the session and has a menu for the operations.
#[component]
pub fn SessionList(ctx: Ctx) -> impl IntoView {
    let groups = move || {
        ctx.state.with(|s| {
            let mut all = s.sessions.clone();
            all.extend(s.archived.iter().cloned());
            group_sessions(&all, &s.projects, s.show_archived)
        })
    };
    let show_archived = move || ctx.state.with(|s| s.show_archived);
    let toggle_archived = move |_| {
        let next = !show_archived();
        ctx.state.update(|s| s.show_archived = next);
        if next {
            load_archived(ctx);
        }
    };
    // Which row's menu is open, and the row being renamed.
    let menu_open: RwSignal<Option<SessionId>> = RwSignal::new(None);
    let renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>> = RwSignal::new(None);
    let dialog: RwSignal<DeleteDialog> = RwSignal::new(DeleteDialog::Closed);

    view! {
        <h2>"Sessions"</h2>
        <button
            type="button"
            class="sessions-archived-toggle"
            aria-pressed=move || if show_archived() { "true" } else { "false" }
            on:click=toggle_archived
        >
            "Show archived"
        </button>
        <For
            each=groups
            key=|group: &Group| group.title.clone()
            children=move |group: Group| {
                // The outer list is keyed by the heading, so Leptos keeps this row when the group's sessions change.
                // The rows therefore read their sessions from the live state, not from the clone this closure got:
                // with the clone, a session created in a group that already existed only showed after a reload.
                let key = group.key.clone();
                let heading = group.title.clone();
                let region_label = heading.clone();
                view! {
                    <section aria-label=region_label>
                        <h3>{heading}</h3>
                        <ul class="sessions">
                            <For
                                each=move || {
                                    groups().into_iter().find(|g| g.key == key).map(|g| g.sessions).unwrap_or_default()
                                }
                                key=|session| session.id.clone()
                                children=move |session| {
                                    session_row(ctx, &session, menu_open, renaming, dialog)
                                }
                            />
                        </ul>
                    </section>
                }
            }
        />
        {move || delete_dialog(ctx, dialog)}
    }
}

/// One session row: the open button, its badge and the menu.
fn session_row(
    ctx: Ctx,
    session: &SessionInfo,
    menu_open: RwSignal<Option<SessionId>>,
    renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>>,
    dialog: RwSignal<DeleteDialog>,
) -> impl IntoView + use<> {
    let id = session.id.clone();
    let (badge, class) = state_badge(&session.state);
    let agent_label = session.agent_id.to_string();
    let selected = move || ctx.state.with(|s| s.open.as_ref() == Some(&id));
    let open_id = session.id.clone();
    let title = session.title.clone();
    let menu_id = session.id.clone();
    let is_menu_open = {
        let menu_id = session.id.clone();
        move || menu_open.get() == Some(menu_id.clone())
    };
    let expanded_open = {
        let check = is_menu_open.clone();
        move || if check() { "true" } else { "false" }
    };
    let items = menu_items(session);
    let disabled_archive = archive_disabled_reason(session);
    let archive_hint = disabled_archive.unwrap_or("");
    let row_title = session.title.clone();
    let session_for_menu = session.clone();
    let rename_slot = session.id.clone();
    let trigger_id = menu_button_id(&session.id);
    let trigger_dom = StoredValue::new(menu_button_id(&session.id));
    let item_dom =
        StoredValue::new((0..items.len()).map(|i| menu_item_id(&session.id, i)).collect::<Vec<String>>());
    let item_count = items.len();
    let focus_idx: RwSignal<usize> = RwSignal::new(0);

    view! {
        <li>
            <div class="session-row">
                <button
                    type="button"
                    class="session"
                    aria-current=move || if selected() { "true" } else { "false" }
                    on:click=move |_| open(ctx, open_id.clone())
                >
                    <span class="session-title">{row_title}</span>
                    <span class="muted">{agent_label}</span>
                    <span class=format!("badge {class}")>{badge}</span>
                </button>
                <button
                    type="button"
                    id=trigger_id
                    class="session-menu-button"
                    aria-haspopup="menu"
                    aria-expanded=expanded_open
                    aria-label=format!("Actions for {title}")
                    on:click=move |_| {
                        let opening = menu_open.get() != Some(menu_id.clone());
                        menu_open.set(if opening { Some(menu_id.clone()) } else { None });
                        if opening {
                            focus_idx.set(0);
                            let first = menu_item_id(&menu_id, 0);
                            set_timeout(move || focus_by_id(&first), Duration::ZERO);
                        }
                    }
                >
                    "…"
                </button>
            </div>
            <Show when=is_menu_open.clone()>
                <ul
                    class="session-menu"
                    role="menu"
                    on:keydown=move |ev: KeyboardEvent| {
                        let pressed = ev.key();
                        if pressed == "Escape" {
                            ev.prevent_default();
                            menu_open.set(None);
                            trigger_dom.with_value(|id| focus_by_id(id));
                        } else if let Some(next) = next_menu_index(focus_idx.get_untracked(), &pressed, item_count) {
                            ev.prevent_default();
                            focus_idx.set(next);
                            item_dom.with_value(|ids| {
                                if let Some(id) = ids.get(next) {
                                    focus_by_id(id);
                                }
                            });
                        }
                    }
                >
                    {items
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(index, item)| {
                            let sid = session_for_menu.id.clone();
                            let current = session_for_menu.title.clone();
                            let label = item_label(item);
                            let is_archive = item == MenuItem::Archive;
                            let disabled = is_archive && !archive_hint.is_empty();
                            let dom_id = menu_item_id(&sid, index);
                            view! {
                                <li role="none">
                                    <button
                                        type="button"
                                        role="menuitem"
                                        id=dom_id
                                        tabindex=move || if focus_idx.get() == index { "0" } else { "-1" }
                                        aria-disabled=if disabled { "true" } else { "false" }
                                        title=if is_archive { archive_hint } else { "" }
                                        on:click=move |_| {
                                            if disabled {
                                                return;
                                            }
                                            menu_open.set(None);
                                            if item != MenuItem::Delete {
                                                focus_by_id(&menu_button_id(&sid));
                                            }
                                            run_menu_item(ctx, item, sid.clone(), current.clone(), renaming, dialog);
                                        }
                                    >
                                        {label}
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            </Show>
            <Show when=move || renaming.with(|r| r.as_ref().is_some_and(|(rid, _, _)| *rid == rename_slot))>
                {rename_field(ctx, renaming)}
            </Show>
        </li>
    }
}

/// Runs a menu entry. Rename opens the inline field; delete opens the dialog; the rest send a command.
fn run_menu_item(
    ctx: Ctx,
    item: MenuItem,
    id: SessionId,
    title: String,
    renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>>,
    dialog: RwSignal<DeleteDialog>,
) {
    match item {
        MenuItem::Rename => renaming.set(Some((id, title, None))),
        MenuItem::Archive => archive(ctx, id),
        MenuItem::Restore => restore(ctx, id),
        MenuItem::Resume => resume(ctx, id),
        MenuItem::Delete => {
            let (next, _) = step_delete(dialog.get(), DeleteStep::Ask(id));
            dialog.set(next);
        }
    }
}

/// The inline rename field. Enter confirms (after validation), Escape cancels.
fn rename_field(
    ctx: Ctx,
    renaming: RwSignal<Option<(SessionId, String, Option<&'static str>)>>,
) -> impl IntoView {
    let draft = move || renaming.with(|r| r.as_ref().map_or_else(String::new, |(_, text, _)| text.clone()));
    let error = move || renaming.with(|r| r.as_ref().and_then(|(_, _, err)| *err));
    let confirm = move || {
        let Some((id, text, _)) = renaming.get() else {
            return;
        };
        match validate_title(&text) {
            Ok(title) => {
                rename(ctx, id, title);
                renaming.set(None);
            }
            Err(err) => renaming.set(Some((id, text, Some(err.message())))),
        }
    };
    view! {
        <div class="rename">
            <input
                type="text"
                aria-label="Session name"
                aria-invalid=move || if error().is_some() { "true" } else { "false" }
                prop:value=draft
                on:input=move |ev| {
                    let text = event_target_value(&ev);
                    renaming.update(|r| {
                        if let Some((_, value, err)) = r.as_mut() {
                            *value = text;
                            *err = None;
                        }
                    });
                }
                on:keydown=move |ev: KeyboardEvent| match ev.key().as_str() {
                    "Enter" => {
                        ev.prevent_default();
                        confirm();
                    }
                    "Escape" => renaming.set(None),
                    _ => {}
                }
            />
            <Show when=move || error().is_some()>
                <p role="alert" class="field-error">{move || error().unwrap_or_default()}</p>
            </Show>
        </div>
    }
}

/// The delete confirmation dialog, rendered only while one is open. Focus is trapped inside it, Escape cancels, and
/// focus returns to the menu trigger of the session it was opened for.
fn delete_dialog(ctx: Ctx, dialog: RwSignal<DeleteDialog>) -> impl IntoView {
    move || match dialog.get() {
        DeleteDialog::Closed => None,
        DeleteDialog::Confirming(id) => {
            let return_to = menu_button_id(&id);
            // Focus starts on Cancel, so an accidental Enter cannot delete.
            set_timeout(move || focus_by_id(DELETE_DIALOG_BUTTONS[0]), Duration::ZERO);
            let close = move || {
                let (next, _) = step_delete(dialog.get(), DeleteStep::Cancel);
                dialog.set(next);
                focus_by_id(&return_to);
            };
            let close_for_escape = close.clone();
            let close_for_button = close.clone();
            Some(view! {
                <div
                    role="alertdialog"
                    aria-modal="true"
                    aria-labelledby="delete-session-question"
                    class="dialog"
                    on:keydown=move |ev: KeyboardEvent| match ev.key().as_str() {
                        "Escape" => {
                            ev.prevent_default();
                            close_for_escape();
                        }
                        "Tab" => {
                            ev.prevent_default();
                            trap_tab(ev.shift_key());
                        }
                        _ => {}
                    }
                >
                    <p id="delete-session-question">{DELETE_QUESTION}</p>
                    <button
                        type="button"
                        id=DELETE_DIALOG_BUTTONS[0]
                        on:click=move |_| close_for_button()
                    >
                        "Cancel"
                    </button>
                    <button
                        type="button"
                        id=DELETE_DIALOG_BUTTONS[1]
                        class="danger"
                        on:click=move |_| {
                            let (next, done) = step_delete(dialog.get(), DeleteStep::Confirm);
                            dialog.set(next);
                            if let Some(session) = done {
                                delete(ctx, session);
                            }
                        }
                    >
                        "Delete"
                    </button>
                </div>
            })
        }
    }
}
