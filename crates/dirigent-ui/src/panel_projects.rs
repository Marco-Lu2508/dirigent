//! The projects panel: add form, project list, the selected project's header, scripts and run output.

mod scripts;

use dirigent_types::{ProjectId, ProjectInfo, ScriptRunId, ScriptRunStatus};
use leptos::prelude::*;

use crate::act_projects;
use crate::app::Ctx;
use crate::run_view::{RunList, RunView};
use scripts::ScriptEditor;

/// The project with `id`, if the state still holds it.
fn find_project(ctx: Ctx, id: Option<ProjectId>) -> Option<ProjectInfo> {
    let id = id?;
    ctx.state.with(|s| s.projects.iter().find(|p| p.id == id).cloned())
}

/// A CSS colour for a swatch, if the project's colour is a `#rrggbb` value.
#[must_use]
pub fn swatch_style(color: Option<&str>) -> String {
    match color {
        Some(c) if c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit()) => {
            format!("background: {c}")
        }
        _ => String::new(),
    }
}

/// Projects panel: add form and list on top, the selected project's scripts and the output of the selected run below.
#[component]
pub fn ProjectsPanel(ctx: Ctx) -> impl IntoView {
    let selected = RwSignal::new(None::<ProjectId>);
    let run_selected = RwSignal::new(None::<ScriptRunId>);
    let empty = move || ctx.state.with(|s| s.projects.is_empty());
    // Runs that lost a chunk of output are fetched again here, once per gap.
    Effect::new(move |_| {
        if ctx.state.with(|s| !s.needs_refetch.is_empty()) {
            act_projects::dispatch_refetches(ctx);
        }
    });
    let running = move || {
        let id = run_selected.get()?;
        ctx.state.with(|s| s.runs.iter().find(|r| r.id == id).map(|r| r.status == ScriptRunStatus::Running))
    };

    view! {
        <section class="projects" aria-label="Projects">
            <h2>"Projects"</h2>
            <AddProject ctx=ctx />
            <Show when=empty>
                <p class="muted empty">"No projects yet. Add a folder above."</p>
            </Show>
            <ul class="project-list" aria-label="Project list">
                <For
                    each=move || ctx.state.with(|s| s.projects.clone())
                    key=|p| p.id.clone()
                    children=move |p: ProjectInfo| {
                        let id = p.id.clone();
                        let count_id = p.id.clone();
                        let pressed_id = p.id.clone();
                        let sessions = move || {
                            ctx.state.with(|s| s.sessions.iter().filter(|x| x.project_id.as_ref() == Some(&count_id)).count())
                        };
                        let swatch = swatch_style(p.color.as_deref());
                        view! {
                            <li>
                                <span class="swatch" aria-hidden="true" style=swatch></span>
                                <button
                                    type="button"
                                    class="project-select"
                                    aria-pressed=move || (selected.get().as_ref() == Some(&pressed_id)).to_string()
                                    on:click=move |_| selected.set(Some(id.clone()))
                                >
                                    {p.name.clone()}
                                </button>
                                <span class="muted project-path">{p.path.clone()}</span>
                                <span class="session-count">{move || format!("{} sessions", sessions())}</span>
                            </li>
                        }
                    }
                />
            </ul>
            <Show when=move || find_project(ctx, selected.get()).is_some()>
                <ProjectHeader ctx=ctx selected=selected />
                <ScriptEditor ctx=ctx selected=selected run_selected=run_selected />
            </Show>
            <Show when=move || running() == Some(true)>
                <button
                    type="button"
                    class="stop-run"
                    on:click=move |_| {
                        if let Some(id) = run_selected.get_untracked() {
                            act_projects::stop_script(ctx, id);
                        }
                    }
                >
                    "Stop run"
                </button>
            </Show>
            <RunList ctx=ctx project=Signal::derive(move || selected.get()) run_selected=run_selected />
            <RunView ctx=ctx run_id=Signal::derive(move || run_selected.get()) />
        </section>
    }
}

/// Form that adds a project by absolute path. The name is optional.
#[component]
fn AddProject(ctx: Ctx) -> impl IntoView {
    let path = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        act_projects::add_project(ctx, path.get_untracked(), name.get_untracked());
    };
    view! {
        <form class="add-project" on:submit=submit>
            <label>
                "Folder path (absolute)"
                <input
                    type="text"
                    required
                    prop:value=move || path.get()
                    on:input=move |ev| path.set(event_target_value(&ev))
                />
            </label>
            <label>
                "Name (optional)"
                <input
                    type="text"
                    maxlength="80"
                    prop:value=move || name.get()
                    on:input=move |ev| name.set(event_target_value(&ev))
                />
            </label>
            <button type="submit">"Add project"</button>
        </form>
    }
}

/// Rename, colour and remove for the selected project. Removing keeps its sessions and files.
#[component]
fn ProjectHeader(ctx: Ctx, selected: RwSignal<Option<ProjectId>>) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let color = RwSignal::new(String::new());
    let project = move || find_project(ctx, selected.get());
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if let Some(p) = project() {
            let n = name.get_untracked();
            let c = color.get_untracked();
            act_projects::update_project(
                ctx,
                p.id,
                (!n.trim().is_empty()).then_some(n),
                (!c.is_empty()).then_some(c),
                None,
            );
        }
    };
    let remove = move |_| {
        if let Some(p) = project() {
            act_projects::remove_project(ctx, p.id);
            selected.set(None);
        }
    };
    view! {
        <section class="project-header" aria-label="Selected project">
            <h3>{move || project().map_or_else(String::new, |p| p.name)}</h3>
            <form on:submit=save>
                <label>
                    "Rename"
                    <input type="text" maxlength="80" prop:value=move || name.get() on:input=move |ev| name.set(event_target_value(&ev)) />
                </label>
                <label>
                    "Colour (#rrggbb)"
                    <input type="text" maxlength="7" prop:value=move || color.get() on:input=move |ev| color.set(event_target_value(&ev)) />
                </label>
                <button type="submit">"Save project"</button>
            </form>
            <button type="button" class="danger" on:click=remove>"Remove project"</button>
            <p class="muted">"Sessions and files stay."</p>
        </section>
    }
}
