//! Script editor of the selected project: the setup slot, run scripts with Run, and the last exit code.

use dirigent_types::{ProjectId, ProjectScript, ScriptId, ScriptKind, ScriptRunId};
use leptos::prelude::*;

use crate::act_projects;
use crate::app::Ctx;

/// Label of the exit-code chip for a script.
#[must_use]
pub fn exit_label(script: &ProjectScript) -> String {
    script.last_exit_code.map_or_else(|| "not run yet".to_owned(), |code| format!("last exit {code}"))
}

/// Scripts of the project `selected`, with a form to save new or changed ones.
#[component]
pub fn ScriptEditor(
    ctx: Ctx,
    selected: RwSignal<Option<ProjectId>>,
    run_selected: RwSignal<Option<ScriptRunId>>,
) -> impl IntoView {
    let project = move || {
        let id = selected.get()?;
        ctx.state.with(|s| s.projects.iter().find(|p| p.id == id).cloned())
    };
    let kind = RwSignal::new(ScriptKind::Run);
    let name = RwSignal::new(String::new());
    let command = RwSignal::new(String::new());
    let save = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if let Some(p) = project() {
            act_projects::save_script(
                ctx,
                p.id,
                None,
                kind.get_untracked(),
                name.get_untracked(),
                command.get_untracked(),
            );
        }
    };
    view! {
        <section class="script-editor" aria-label="Scripts">
            <h3>"Scripts"</h3>
            <ul class="script-list">
                <For
                    each=move || project().map_or_else(Vec::new, |p| p.scripts)
                    key=|s| s.id.clone()
                    children=move |s: ProjectScript| {
                        let script_id: ScriptId = s.id.clone();
                        let label = exit_label(&s);
                        let run_name = s.name.clone();
                        view! {
                            <li>
                                <span>{s.name.clone()}</span>
                                <span class="chip">{label}</span>
                                <button
                                    type="button"
                                    on:click=move |_| {
                                        if let Some(p) = project() {
                                            act_projects::run_script(ctx, run_selected, p.id, script_id.clone());
                                        }
                                    }
                                >
                                    {format!("Run {run_name}")}
                                </button>
                            </li>
                        }
                    }
                />
            </ul>
            <form class="script-form" on:submit=save>
                <label>
                    "Kind"
                    <select on:change=move |ev| {
                        kind.set(if event_target_value(&ev) == "setup" { ScriptKind::Setup } else { ScriptKind::Run });
                    }>
                        <option value="run">"Run script"</option>
                        <option value="setup" disabled=move || !project().is_some_and(|p| act_projects::can_add_setup(&p))>
                            "Setup script (one per project)"
                        </option>
                    </select>
                </label>
                <label>
                    "Name (1 to 60 characters)"
                    <input
                        type="text"
                        maxlength="60"
                        prop:value=move || name.get()
                        on:input=move |ev| name.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    "Command (1 to 8192 characters)"
                    <input
                        type="text"
                        maxlength="8192"
                        prop:value=move || command.get()
                        on:input=move |ev| command.set(event_target_value(&ev))
                    />
                </label>
                <button type="submit">"Save script"</button>
            </form>
        </section>
    }
}
