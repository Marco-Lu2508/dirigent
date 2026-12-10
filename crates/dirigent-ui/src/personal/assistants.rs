//! Personal assistants section of the personal pane (Dir7): the stored assistants of `POST /api/v1/assistants`
//! with create/edit by upsert and delete behind a confirmation modal. Transport is the shared `api` helper; the
//! draft logic is pure in `assistants_logic` and tested natively. Untrusted text (names, instructions) is rendered
//! as text nodes only.

use dirigent_protocol::api::{
    Ack, AssistantDeleteRequest, AssistantList, AssistantUpsertRequest, PersonalAssistant,
};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::assistants_logic::{AssistantDraft, agent_choices, empty_text, upsert_body};
use crate::api::post;
use crate::app::Ctx;

/// The form signals of the assistants section, bundled so the row, form and dialog helpers share them. Every
/// signal is a `Copy` handle, so the bundle is `Copy` too.
#[derive(Clone, Copy)]
struct FormSignals {
    /// The draft being typed.
    draft: RwSignal<AssistantDraft>,
    /// The stored id being edited; `None` creates a new assistant.
    editing_id: RwSignal<Option<String>>,
    /// The inline form error, if any.
    form_error: RwSignal<Option<String>>,
    /// A save or delete request is in flight.
    saving: RwSignal<bool>,
    /// The stored assistants.
    assistants: RwSignal<Vec<PersonalAssistant>>,
    /// The last outcome line.
    status: RwSignal<String>,
}

/// Loads the assistants (`POST /api/v1/assistants` with an empty body lists). An error is shown, never hidden.
async fn load(
    csrf: String,
    assistants: RwSignal<Vec<PersonalAssistant>>,
    loading: RwSignal<bool>,
    load_error: RwSignal<Option<String>>,
) {
    loading.set(true);
    load_error.set(None);
    match post::<_, AssistantList>(routes::ASSISTANTS, Some(csrf.as_str()), &serde_json::json!({})).await {
        Ok(list) => assistants.set(list.assistants),
        Err(err) => load_error.set(Some(err.message)),
    }
    loading.set(false);
}

/// Sends one upsert and adopts the returned full list, so the list cannot drift from the server after a save.
async fn save_request(csrf: String, body: AssistantUpsertRequest, form: FormSignals) {
    match post::<_, AssistantList>(routes::ASSISTANTS, Some(csrf.as_str()), &body).await {
        Ok(list) => {
            form.assistants.set(list.assistants);
            form.editing_id.set(None);
            form.status.set("Assistant saved.".to_owned());
        }
        Err(err) => form.form_error.set(Some(err.message)),
    }
    form.saving.set(false);
}

/// Deletes one assistant and removes it from the shown list only after the server confirmed.
async fn delete_request(csrf: String, target: PersonalAssistant, form: FormSignals) {
    let body = AssistantDeleteRequest { id: target.id.clone() };
    match post::<_, Ack>(routes::ASSISTANT_DELETE, Some(csrf.as_str()), &body).await {
        Ok(_) => {
            form.status.set(format!("Deleted {}.", target.name));
            if form.editing_id.get_untracked().as_deref() == Some(target.id.as_str()) {
                form.editing_id.set(None);
                form.draft.set(AssistantDraft::default());
            }
            form.assistants.update(|list| list.retain(|a| a.id != target.id));
        }
        Err(err) => form.status.set(format!("Could not delete {}: {}", target.name, err.message)),
    }
    form.saving.set(false);
}

/// Fills the form from a stored assistant for editing.
fn start_edit(assistant: &PersonalAssistant, form: FormSignals) {
    form.editing_id.set(Some(assistant.id.clone()));
    form.draft.set(AssistantDraft::from_assistant(assistant));
    form.form_error.set(None);
    form.status.set(String::new());
}

/// A blank draft, with the first offered agent preselected when there is one.
fn fresh_draft(choices: &[(String, String)]) -> AssistantDraft {
    AssistantDraft {
        agent_id: choices.first().map_or_else(String::new, |(id, _)| id.clone()),
        ..AssistantDraft::default()
    }
}

/// One stored assistant as a list row: name, agent, instructions, edit and delete actions.
#[allow(clippy::needless_pass_by_value)] // The returned view is 'static and owns the row's clones.
fn assistant_row(
    assistant: PersonalAssistant,
    form: FormSignals,
    deleting: RwSignal<Option<PersonalAssistant>>,
) -> impl IntoView {
    let agent = assistant.agent_id.as_str().to_owned();
    let instructions = assistant.standing_instructions.clone().unwrap_or_default();
    let has_instructions = !instructions.is_empty();
    let for_edit = assistant.clone();
    let for_delete = assistant.clone();
    view! {
        <li class="assistants-row">
            <div class="assistants-row-main">
                <span class="assistants-name">{assistant.name.clone()}</span>
                <span class="assistants-agent muted">{agent}</span>
                <span class="assistants-instructions muted" hidden=move || !has_instructions>
                    {instructions.clone()}
                </span>
            </div>
            <span class="assistants-row-actions">
                <button type="button" class="git-button" on:click=move |_| start_edit(&for_edit, form)>
                    "Edit"
                </button>
                <button
                    type="button"
                    class="git-button danger"
                    on:click=move |_| deleting.set(Some(for_delete.clone()))
                >
                    "Delete"
                </button>
            </span>
        </li>
    }
}

/// The create/edit form: name, agent choice, options JSON text and standing instructions, with the validation
/// error shown inline above the actions.
fn assistant_form(ctx: Ctx, form: FormSignals, choices: Memo<Vec<(String, String)>>) -> impl IntoView {
    let new_draft = move |_| {
        form.editing_id.set(None);
        form.draft.set(fresh_draft(&choices.get_untracked()));
        form.form_error.set(None);
        form.status.set(String::new());
    };
    let save = move || {
        if form.saving.get_untracked() {
            return;
        }
        let current = form.draft.get_untracked();
        let id = form.editing_id.get_untracked();
        let body = match upsert_body(id.as_deref(), &current) {
            Ok(body) => body,
            Err(err) => {
                form.form_error.set(Some(err.message()));
                return;
            }
        };
        form.form_error.set(None);
        form.saving.set(true);
        let csrf = ctx.csrf.get_untracked();
        spawn_local(save_request(csrf, body, form));
    };
    view! {
        <form
            class="assistants-form"
            on:submit=move |ev| {
                ev.prevent_default();
                save();
            }
        >
            <label for="assistant-name">"Name"</label>
            <input
                id="assistant-name"
                type="text"
                prop:value=move || form.draft.with(|d| d.name.clone())
                on:input=move |ev| form.draft.update(|d| d.name = event_target_value(&ev))
            />
            <label for="assistant-agent">"Agent"</label>
            <select
                id="assistant-agent"
                on:change=move |ev| form.draft.update(|d| d.agent_id = event_target_value(&ev))
            >
                {move || {
                    let current = form.draft.with(|d| d.agent_id.clone());
                    choices
                        .get()
                        .into_iter()
                        .map(|(id, label)| {
                            let value = id.clone();
                            let wanted = current.clone();
                            let selected_now = move || wanted == value;
                            view! { <option value=id selected=selected_now>{label}</option> }
                        })
                        .collect_view()
                }}
            </select>
            <label for="assistant-options">"Options (JSON, optional)"</label>
            <textarea
                id="assistant-options"
                prop:value=move || form.draft.with(|d| d.options_text.clone())
                on:input=move |ev| form.draft.update(|d| d.options_text = event_target_value(&ev))
                placeholder="{\"model\": \"…\"}"
            ></textarea>
            <label for="assistant-instructions">"Standing instructions"</label>
            <textarea
                id="assistant-instructions"
                prop:value=move || form.draft.with(|d| d.standing_instructions.clone())
                on:input=move |ev| form.draft.update(|d| d.standing_instructions = event_target_value(&ev))
            ></textarea>
            <Show when=move || form.form_error.get().is_some()>
                <p role="alert" class="assistants-error">{move || form.form_error.get().unwrap_or_default()}</p>
            </Show>
            <div class="assistants-actions">
                <button type="submit" class="git-button" disabled=move || form.saving.get()>
                    {move || if form.editing_id.get().is_some() { "Save changes" } else { "Create assistant" }}
                </button>
                <button type="button" class="git-button" on:click=new_draft>"New"</button>
            </div>
        </form>
    }
}

/// The delete confirmation modal, over the section backdrop pattern of the logs panel. Cancel changes nothing.
fn delete_dialog(
    ctx: Ctx,
    form: FormSignals,
    deleting: RwSignal<Option<PersonalAssistant>>,
) -> impl IntoView {
    let confirm_delete = move |_| {
        let Some(target) = deleting.get_untracked() else { return };
        deleting.set(None);
        form.saving.set(true);
        let csrf = ctx.csrf.get_untracked();
        spawn_local(delete_request(csrf, target, form));
    };
    view! {
        <Show when=move || deleting.get().is_some()>
            <div class="dialog-backdrop">
                <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="assistant-delete-title">
                    <h3 id="assistant-delete-title">
                        {move || format!("Delete {}?", deleting.with(|d| d.as_ref().map_or_else(String::new, |a| a.name.clone())))}
                    </h3>
                    <p class="muted">"This permanently removes the stored assistant. Sessions already started from it are not affected."</p>
                    <div class="dialog-actions">
                        <button type="button" class="git-button" on:click=move |_| deleting.set(None)>"Cancel"</button>
                        <button type="button" class="git-button danger" on:click=confirm_delete>"Delete"</button>
                    </div>
                </div>
            </div>
        </Show>
    }
}

/// The personal assistants section: list, create/edit form, delete confirmation. Mounted inside `PersonalPane`.
#[component]
pub fn AssistantsSection(ctx: Ctx) -> impl IntoView {
    let assistants = RwSignal::new(Vec::<PersonalAssistant>::new());
    let loading = RwSignal::new(true);
    let load_error = RwSignal::new(None::<String>);
    let form = FormSignals {
        draft: RwSignal::new(AssistantDraft::default()),
        editing_id: RwSignal::new(None),
        form_error: RwSignal::new(None),
        saving: RwSignal::new(false),
        assistants,
        status: RwSignal::new(String::new()),
    };
    let deleting = RwSignal::new(None::<PersonalAssistant>);
    // Agent choices come from the configured agents in the shared state (bootstrap), available first.
    let choices = Memo::new(move |_| {
        ctx.state
            .with(|s| agent_choices(s.agents.iter().map(|a| (a.id.as_str(), a.name.as_str(), a.available))))
    });

    let reload = move || {
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move { load(csrf, assistants, loading, load_error).await });
    };
    reload();

    view! {
        <section class="assistants" aria-labelledby="assistants-title">
            <h3 id="assistants-title">"Personal assistants"</h3>
            <p class="muted">
                "Named setups stored on the server. Saving creates or updates the assistant; starting a session
                from one is not wired into the composer yet."
            </p>
            <Show when=move || loading.get()>
                <p role="status">"Loading assistants…"</p>
            </Show>
            <Show when=move || load_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Could not load assistants: {}", load_error.get().unwrap_or_default())}
                    <button type="button" class="git-button" on:click=move |_| reload()>"Retry"</button>
                </p>
            </Show>
            <Show when=move || !loading.get() && load_error.get().is_none() && assistants.get().is_empty()>
                <p class="muted">{empty_text()}</p>
            </Show>
            <ul class="assistants-list">
                {move || assistants.get().into_iter().map(|a| assistant_row(a, form, deleting)).collect_view()}
            </ul>
            {assistant_form(ctx, form, choices)}
            <p role="status">{move || form.status.get()}</p>
            {delete_dialog(ctx, form, deleting)}
        </section>
    }
}
