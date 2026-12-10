//! Skill packs section of the capabilities page (Dir8): the installed packs (`GET/POST/DELETE
//! /api/v1/skills/packs`, `POST .../backup`), installing a pack from a directory on the server, adopting files
//! that are already in place, and removing a pack behind a confirmation modal. Form bodies are built by the pure
//! `skills_logic` and tested natively. Untrusted text (names, versions, paths) is rendered as text nodes only.

use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::mcp_logic::agent_choices;
use super::skills_logic::{
    SkillBackupResponse, SkillPackView, SkillPacksResponse, adopt_body, backup_message, delete_confirm_body,
    delete_confirm_title, empty_text, install_body, pack_backup_path, pack_path,
};
use crate::api::{del, get, post, post_empty};
use crate::app::Ctx;

/// The signals of the skill packs section, bundled so the row, form and dialog helpers share them.
#[derive(Clone, Copy)]
struct Signals {
    /// Installed packs as the server lists them.
    packs: RwSignal<Vec<SkillPackView>>,
    /// The pack the remove dialog is about.
    deleting: RwSignal<Option<SkillPackView>>,
    /// The install directory being typed.
    install_path: RwSignal<String>,
    /// The install target agent; empty means the pack manifest's agent.
    install_agent: RwSignal<String>,
    /// The adopt agent.
    adopt_agent: RwSignal<String>,
    /// The adopt skill name.
    adopt_name: RwSignal<String>,
    /// The adopt version.
    adopt_version: RwSignal<String>,
    /// The adopt file lines.
    adopt_files: RwSignal<String>,
    /// The inline form error.
    form_error: RwSignal<Option<String>>,
    /// The last outcome line.
    status: RwSignal<String>,
    /// A request is in flight.
    busy: RwSignal<bool>,
}

/// Loads the installed packs (`GET skills/packs`).
async fn load(csrf: String, signals: Signals, loading: RwSignal<bool>, load_error: RwSignal<Option<String>>) {
    loading.set(true);
    load_error.set(None);
    match get::<SkillPacksResponse>(routes::SKILLS_PACKS, Some(csrf.as_str())).await {
        Ok(list) => signals.packs.set(list.packs),
        Err(err) => load_error.set(Some(err.message)),
    }
    loading.set(false);
}

/// Reloads the pack list into the section signals.
fn reload(ctx: Ctx, signals: Signals, loading: RwSignal<bool>, load_error: RwSignal<Option<String>>) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(load(csrf, signals, loading, load_error));
}

/// Installs one pack from a server directory, then reloads the list.
async fn install_request(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
    body: super::skills_logic::SkillInstallBody,
) {
    let csrf = ctx.csrf.get_untracked();
    match post::<_, SkillPackView>(routes::SKILLS_PACKS, Some(csrf.as_str()), &body).await {
        Ok(view) => {
            signals.status.set(format!("Installed {} {}.", view.name, view.version));
            signals.install_path.set(String::new());
            reload(ctx, signals, loading, load_error);
        }
        Err(err) => signals.form_error.set(Some(err.message)),
    }
    signals.busy.set(false);
}

/// Adopts existing skill files into the index, then reloads the list.
async fn adopt_request(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
    body: super::skills_logic::SkillAdoptBody,
) {
    let csrf = ctx.csrf.get_untracked();
    match post_empty(routes::SKILLS_ADOPT, Some(csrf.as_str()), &body).await {
        Ok(()) => {
            signals.status.set(format!("Adopted {} {} into the index.", body.name, body.version));
            signals.adopt_name.set(String::new());
            signals.adopt_version.set(String::new());
            signals.adopt_files.set(String::new());
            reload(ctx, signals, loading, load_error);
        }
        Err(err) => signals.form_error.set(Some(err.message)),
    }
    signals.busy.set(false);
}

/// Writes the tar backup of one pack and reports the archive file name.
async fn backup_request(ctx: Ctx, signals: Signals, pack: SkillPackView) {
    let csrf = ctx.csrf.get_untracked();
    match post::<_, SkillBackupResponse>(
        &pack_backup_path(&pack.id),
        Some(csrf.as_str()),
        &serde_json::json!({}),
    )
    .await
    {
        Ok(response) => signals.status.set(backup_message(&response.file)),
        Err(err) => signals.status.set(format!("Could not back up {}: {}", pack.name, err.message)),
    }
    signals.busy.set(false);
}

/// Removes one pack after the confirmation dialog, then reloads the list.
async fn delete_request(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
    target: SkillPackView,
) {
    let csrf = ctx.csrf.get_untracked();
    match del(&pack_path(&target.id), Some(csrf.as_str())).await {
        Ok(()) => {
            signals.status.set(format!("Removed skill pack {}.", target.name));
            reload(ctx, signals, loading, load_error);
        }
        Err(err) => signals.status.set(format!("Could not remove {}: {}", target.name, err.message)),
    }
    signals.busy.set(false);
}

/// One installed pack as a list row: name, version, agent, file count and its actions.
#[allow(clippy::needless_pass_by_value)] // The returned view is 'static and owns the row's clones.
fn pack_row(pack: SkillPackView, ctx: Ctx, signals: Signals) -> impl IntoView {
    let detail = format!("{} · {} files", pack.version, pack.files);
    let for_backup = pack.clone();
    let for_delete = pack.clone();
    view! {
        <li class="skills-row">
            <div class="skills-row-main">
                <span class="skills-name">{pack.name.clone()}</span>
                <span class="skills-agent muted">{pack.agent.clone()}</span>
                <span class="skills-detail muted">{detail}</span>
            </div>
            <span class="skills-row-actions">
                <button
                    type="button"
                    class="git-button"
                    disabled=move || signals.busy.get()
                    on:click=move |_| {
                        signals.busy.set(true);
                        signals.status.set(String::new());
                        spawn_local(backup_request(ctx, signals, for_backup.clone()));
                    }
                >
                    "Backup"
                </button>
                <button
                    type="button"
                    class="git-button danger"
                    disabled=move || signals.busy.get()
                    on:click=move |_| signals.deleting.set(Some(for_delete.clone()))
                >
                    "Remove"
                </button>
            </span>
        </li>
    }
}

/// An agent `<select>` bound to a signal; `blank_label` offers the empty choice when given.
fn agent_select(
    id: &'static str,
    value: RwSignal<String>,
    choices: Memo<Vec<(String, String)>>,
    blank_label: Option<&'static str>,
) -> impl IntoView {
    view! {
        <select
            id=id
            on:change=move |ev| value.set(event_target_value(&ev))
        >
            {move || {
                let current = value.get();
                let blank = blank_label.map(|label| {
                    let selected_now = current.is_empty();
                    view! { <option value="" selected=selected_now>{label}</option> }.into_any()
                });
                let options = choices
                    .get()
                    .into_iter()
                    .map(|(choice_id, label)| {
                        let wanted = current.clone();
                        let option_value = choice_id.clone();
                        let selected_now = move || wanted == option_value;
                        view! { <option value=choice_id selected=selected_now>{label}</option> }.into_any()
                    })
                    .collect_view();
                let mut all: Vec<_> = blank.into_iter().collect();
                all.extend(options);
                all.into_iter().collect_view()
            }}
        </select>
    }
}

/// The remove confirmation modal. Cancel changes nothing.
fn delete_dialog(
    ctx: Ctx,
    signals: Signals,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) -> impl IntoView {
    let confirm_delete = move |_| {
        let Some(target) = signals.deleting.get_untracked() else { return };
        signals.deleting.set(None);
        signals.busy.set(true);
        spawn_local(delete_request(ctx, signals, loading, load_error, target));
    };
    view! {
        <Show when=move || signals.deleting.get().is_some()>
            <div class="dialog-backdrop">
                <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="skills-delete-title">
                    <h3 id="skills-delete-title">
                        {move || {
                            signals.deleting.with(|d| {
                                d.as_ref().map_or_else(String::new, |p| delete_confirm_title(&p.name))
                            })
                        }}
                    </h3>
                    <p class="muted">{delete_confirm_body()}</p>
                    <div class="dialog-actions">
                        <button
                            type="button"
                            class="git-button"
                            on:click=move |_| signals.deleting.set(None)
                        >
                            "Cancel"
                        </button>
                        <button
                            type="button"
                            class="git-button danger"
                            disabled=move || signals.busy.get()
                            on:click=confirm_delete
                        >
                            "Remove"
                        </button>
                    </div>
                </div>
            </div>
        </Show>
    }
}

/// The install and adopt forms with their submit closures. Both validate through `skills_logic` before anything
/// is sent; the error and status lines under the forms belong to them.
fn skills_forms(
    ctx: Ctx,
    signals: Signals,
    choices: Memo<Vec<(String, String)>>,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) -> impl IntoView {
    let install = move || {
        if signals.busy.get_untracked() {
            return;
        }
        let body =
            match install_body(&signals.install_path.get_untracked(), &signals.install_agent.get_untracked())
            {
                Ok(body) => body,
                Err(err) => {
                    signals.form_error.set(Some(err.message().to_owned()));
                    return;
                }
            };
        signals.form_error.set(None);
        signals.status.set(String::new());
        signals.busy.set(true);
        spawn_local(install_request(ctx, signals, loading, load_error, body));
    };
    let adopt = move || {
        if signals.busy.get_untracked() {
            return;
        }
        let body = match adopt_body(
            &signals.adopt_agent.get_untracked(),
            &signals.adopt_name.get_untracked(),
            &signals.adopt_version.get_untracked(),
            &signals.adopt_files.get_untracked(),
        ) {
            Ok(body) => body,
            Err(err) => {
                signals.form_error.set(Some(err.message().to_owned()));
                return;
            }
        };
        signals.form_error.set(None);
        signals.status.set(String::new());
        signals.busy.set(true);
        spawn_local(adopt_request(ctx, signals, loading, load_error, body));
    };
    view! {
        <form
            class="skills-form"
            on:submit=move |ev| {
                ev.prevent_default();
                install();
            }
        >
            <h4>"Install a pack from the server"</h4>
            <label for="skills-install-path">"Pack directory (on the server)"</label>
            <input
                id="skills-install-path"
                type="text"
                prop:value=move || signals.install_path.get()
                on:input=move |ev| signals.install_path.set(event_target_value(&ev))
            />
            <label for="skills-install-agent">"Agent (blank = the pack manifest)"</label>
            {agent_select("skills-install-agent", signals.install_agent, choices, Some("Pack manifest agent"))}
        </form>
        <div class="skills-actions">
            <button
                type="button"
                class="git-button"
                disabled=move || signals.busy.get()
                on:click=move |_| install()
            >
                "Install pack"
            </button>
        </div>

        <form
            class="skills-form"
            on:submit=move |ev| {
                ev.prevent_default();
                adopt();
            }
        >
            <h4>"Adopt files already on disk"</h4>
            <p class="muted">"Records existing skill files in the index without moving them."</p>
            <label for="skills-adopt-agent">"Agent"</label>
            {agent_select("skills-adopt-agent", signals.adopt_agent, choices, None)}
            <label for="skills-adopt-name">"Name"</label>
            <input
                id="skills-adopt-name"
                type="text"
                prop:value=move || signals.adopt_name.get()
                on:input=move |ev| signals.adopt_name.set(event_target_value(&ev))
            />
            <label for="skills-adopt-version">"Version"</label>
            <input
                id="skills-adopt-version"
                type="text"
                prop:value=move || signals.adopt_version.get()
                on:input=move |ev| signals.adopt_version.set(event_target_value(&ev))
            />
            <label for="skills-adopt-files">"Files (one relative path per line)"</label>
            <textarea
                id="skills-adopt-files"
                prop:value=move || signals.adopt_files.get()
                on:input=move |ev| signals.adopt_files.set(event_target_value(&ev))
            ></textarea>
        </form>
        <div class="skills-actions">
            <button
                type="button"
                class="git-button"
                disabled=move || signals.busy.get()
                on:click=move |_| adopt()
            >
                "Adopt files"
            </button>
        </div>

        <Show when=move || signals.form_error.get().is_some()>
            <p role="alert" class="assistants-error">{move || signals.form_error.get().unwrap_or_default()}</p>
        </Show>
        <p role="status">{move || signals.status.get()}</p>
    }
}

/// The skill packs section of the capabilities page. Mounted inside `CapabilitiesPanel`.
#[component]
pub fn SkillsSection(ctx: Ctx) -> impl IntoView {
    let signals = Signals {
        packs: RwSignal::new(Vec::<SkillPackView>::new()),
        deleting: RwSignal::new(None),
        install_path: RwSignal::new(String::new()),
        install_agent: RwSignal::new(String::new()),
        adopt_agent: RwSignal::new(String::new()),
        adopt_name: RwSignal::new(String::new()),
        adopt_version: RwSignal::new(String::new()),
        adopt_files: RwSignal::new(String::new()),
        form_error: RwSignal::new(None),
        status: RwSignal::new(String::new()),
        busy: RwSignal::new(false),
    };
    let loading = RwSignal::new(true);
    let load_error = RwSignal::new(None::<String>);
    let choices = Memo::new(move |_| {
        ctx.state
            .with(|s| agent_choices(s.agents.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.available))))
    });
    reload(ctx, signals, loading, load_error);

    let retry = move |_| reload(ctx, signals, loading, load_error);
    view! {
        <section class="capabilities-subsection skills" aria-labelledby="skills-title">
            <h3 id="skills-title">"Skill packs"</h3>
            <Show when=move || loading.get()>
                <p role="status">"Loading skill packs…"</p>
            </Show>
            <Show when=move || load_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Could not load skill packs: {}", load_error.get().unwrap_or_default())}
                    <button type="button" class="git-button" on:click=retry>"Retry"</button>
                </p>
            </Show>
            <Show when=move || !loading.get() && load_error.get().is_none() && signals.packs.get().is_empty()>
                <p class="muted">{empty_text()}</p>
            </Show>
            <ul class="skills-list">
                {move || signals.packs.get().into_iter().map(|p| pack_row(p, ctx, signals)).collect_view()}
            </ul>

            {skills_forms(ctx, signals, choices, loading, load_error)}
            {delete_dialog(ctx, signals, loading, load_error)}
        </section>
    }
}
