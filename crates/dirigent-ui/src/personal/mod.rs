//! Personal agent pane (P3 CS13b): persona, rules, brain selector, compact button, the hand-off dialog (only the
//! `Conversation` option, Q2), the timeline with cursor paging and the push toggle. Pure logic is in `logic` and
//! tested natively (`tests/personal_view.rs`). Untrusted text (persona, rules, entries) is rendered as text nodes
//! only. DOM parts only compile for wasm32; they were not executed.

pub mod assistants;
pub mod assistants_logic;
pub mod logic;
pub mod push;
pub mod subscription;
pub mod timeline;

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::api::{
    PersonalAgentBody, PersonalCompactRequest, PersonalCreateRequest, PersonalListResponse,
    PersonalUpdateRequest,
};
use dirigent_protocol::routes;
use leptos::prelude::*;
use leptos::task::spawn_local;
use web_sys::RequestCredentials;

use crate::api::{post, post_empty};
use crate::app::Ctx;
use assistants::AssistantsSection;
use logic::{
    HANDOFF_OPTIONS, PersonaDraft, TimelineState, brain_choices, create_body, encode_query, handoff_request,
    update_body, validate_persona,
};
use push::PushToggle;
use timeline::TimelineList;

/// Loads the personal agents, selects the first one when none is selected and fills the form from it.
fn load_agents(
    agents: RwSignal<Vec<String>>,
    selected: RwSignal<Option<String>>,
    draft: RwSignal<PersonaDraft>,
) {
    spawn_local(async move {
        let Ok(list) = push::get_json::<PersonalListResponse>(routes::PERSONAL).await else { return };
        let ids: Vec<String> = list.agents.iter().map(|a| a.id.clone()).collect();
        if selected.get_untracked().is_none() {
            selected.set(ids.first().cloned());
        }
        agents.set(ids);
        if let Some(id) = selected.get_untracked() {
            load_one(id, draft);
        }
    });
}

/// Fetches one agent and fills the persona, rules and brain fields from it.
fn load_one(id: String, draft: RwSignal<PersonaDraft>) {
    spawn_local(async move {
        let path = routes::PERSONAL_AGENT.replace("{id}", &encode_query(&id));
        let Ok(agent) = push::get_json::<PersonalAgentBody>(&path).await else { return };
        draft.set(PersonaDraft {
            name: agent.name,
            persona: agent.persona,
            rules: agent.rules,
            brain_agent_id: agent.brain.agent_id,
            brain_profile: agent.brain.profile.unwrap_or_default(),
        });
    });
}

/// `PUT` of a JSON body with the CSRF header. The shared `api` helpers only send `POST`.
async fn put_json(path: &str, csrf: &str, body: &PersonalUpdateRequest) -> Result<(), ()> {
    let request = gloo_net::http::Request::put(path)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .json(body)
        .map_err(|_| ())?;
    let response = request.send().await.map_err(|_| ())?;
    if response.ok() { Ok(()) } else { Err(()) }
}

/// Creates a personal agent from the create form's draft (`POST personal/create`): validates locally
/// (name included), sends, and on success clears the form, selects the new agent and reloads the list.
#[allow(clippy::too_many_arguments)] // The pane's signals, passed through once per click.
fn create_agent(
    ctx: Ctx,
    create_draft: RwSignal<PersonaDraft>,
    create_error: RwSignal<Option<&'static str>>,
    creating: RwSignal<bool>,
    agents: RwSignal<Vec<String>>,
    selected: RwSignal<Option<String>>,
    draft: RwSignal<PersonaDraft>,
    timeline: RwSignal<TimelineState>,
    status: RwSignal<String>,
) {
    if creating.get_untracked() {
        return;
    }
    let current = create_draft.get_untracked();
    if let Err(e) = validate_persona(&current, true) {
        create_error.set(Some(e.message()));
        return;
    }
    create_error.set(None);
    let body: PersonalCreateRequest = create_body(&current);
    let csrf = ctx.csrf.get_untracked();
    creating.set(true);
    spawn_local(async move {
        match post::<_, PersonalAgentBody>(routes::PERSONAL_CREATE, Some(csrf.as_str()), &body).await {
            Ok(agent) => {
                let id = agent.id.clone();
                create_draft.set(PersonaDraft::default());
                selected.set(Some(id.clone()));
                timeline.update(TimelineState::reset);
                status.set("Personal agent created.".to_owned());
                load_agents(agents, selected, draft);
                load_one(id, draft);
            }
            Err(_) => status.set("Could not create the personal agent.".to_owned()),
        }
        creating.set(false);
    });
}

/// The personal agent pane. The persona and rules are text fields; saving checks the server limits first.
#[component]
pub fn PersonalPane(ctx: Ctx) -> impl IntoView {
    let agents = RwSignal::new(Vec::<String>::new());
    let selected = RwSignal::new(None::<String>);
    let draft = RwSignal::new(PersonaDraft::default());
    // The create form has its own draft, so filling it in never clobbers the edit form of the selected agent.
    let create_draft = RwSignal::new(PersonaDraft::default());
    let create_error = RwSignal::new(None::<&'static str>);
    let creating = RwSignal::new(false);
    let error = RwSignal::new(None::<&'static str>);
    let timeline = RwSignal::new(TimelineState::default());
    let handoff_open = RwSignal::new(false);
    let handoff_cwd = RwSignal::new(String::new());
    let status = RwSignal::new(String::new());
    // Brain choices come from the configured agents in the shared state; unavailable agents are not offered.
    let brains = Memo::new(move |_| {
        ctx.state.with(|s| brain_choices(s.agents.iter().map(|a| (a.id.as_str(), a.available))))
    });
    load_agents(agents, selected, draft);

    let save = move |_| {
        let Some(id) = selected.get_untracked() else { return };
        let current = draft.get_untracked();
        if let Err(e) = validate_persona(&current, false) {
            error.set(Some(e.message()));
            return;
        }
        error.set(None);
        let body = update_body(&id, &current);
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            let res = put_json(routes::PERSONAL, csrf.as_str(), &body).await;
            status.set(if res.is_ok() { "Saved.".to_owned() } else { "Could not save.".to_owned() });
        });
    };

    let create = move |()| {
        create_agent(ctx, create_draft, create_error, creating, agents, selected, draft, timeline, status);
    };

    let compact = move |_| {
        let Some(id) = selected.get_untracked() else { return };
        let body = PersonalCompactRequest { agent_id: id };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            let res = post_empty(routes::PERSONAL_COMPACT, Some(csrf.as_str()), &body).await;
            status.set(if res.is_ok() {
                "Timeline compacted.".to_owned()
            } else {
                "Could not compact.".to_owned()
            });
        });
    };

    let hand_off = move |_| {
        let Some(id) = selected.get_untracked() else { return };
        let Ok(req) = handoff_request("conversation", &id, &handoff_cwd.get_untracked(), "") else {
            error.set(Some("Enter a working directory for the conversation."));
            return;
        };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            let res: Result<dirigent_protocol::api::PersonalHandOffResponse, _> =
                post(routes::PERSONAL_HANDOFF, Some(csrf.as_str()), &req).await;
            status.set(if res.is_ok() {
                "Conversation started.".to_owned()
            } else {
                "Hand-off failed.".to_owned()
            });
            handoff_open.set(false);
        });
    };

    view! {
        <section class="personal" aria-labelledby="personal-title">
            <h2 id="personal-title">"Personal agent"</h2>
            <label for="personal-select">"Agent"</label>
            <select id="personal-select" on:change=move |ev| {
                let id = event_target_value(&ev);
                selected.set(Some(id.clone()));
                timeline.update(TimelineState::reset);
                load_one(id, draft);
            }>
                {move || agents.get().into_iter().map(|id| {
                    let value = id.clone();
                    view! { <option value=value.clone()>{id}</option> }
                }).collect_view()}
            </select>
            <label for="personal-persona">"Persona"</label>
            <textarea id="personal-persona" maxlength="4000" prop:value=move || draft.with(|d| d.persona.clone())
                on:input=move |ev| draft.update(|d| d.persona = event_target_value(&ev))></textarea>
            <label for="personal-rules">"Rules, one per line"</label>
            <textarea id="personal-rules" prop:value=move || draft.with(|d| d.rules.clone())
                on:input=move |ev| draft.update(|d| d.rules = event_target_value(&ev))></textarea>
            <label for="personal-brain">"Brain agent"</label>
            <select id="personal-brain" on:change=move |ev| {
                let value = event_target_value(&ev);
                draft.update(|d| d.brain_agent_id = value);
            }>
                {move || brains.get().into_iter().map(|id| {
                    let value = id.clone();
                    let selected_now = move || draft.with(|d| d.brain_agent_id == value);
                    let label = id.clone();
                    view! { <option value=id selected=selected_now>{label}</option> }
                }).collect_view()}
            </select>
            <p role="alert">{move || error.get().unwrap_or("")}</p>
            <div class="personal-actions">
                <button type="button" on:click=save>"Save"</button>
                <button type="button" on:click=compact>"Compact"</button>
                <button type="button" aria-expanded=move || handoff_open.get().to_string()
                    on:click=move |_| handoff_open.update(|o| *o = !*o)>
                    "Hand off"
                </button>
            </div>
            <Show when=move || handoff_open.get()>
                <div role="dialog" aria-label="Hand off" class="personal-handoff">
                    <label for="handoff-target">"Target"</label>
                    <select id="handoff-target">
                        {HANDOFF_OPTIONS.iter().map(|opt| view! { <option value=*opt>"Conversation"</option> })
                            .collect_view()}
                    </select>
                    <label for="handoff-cwd">"Working directory"</label>
                    <input id="handoff-cwd" type="text" prop:value=move || handoff_cwd.get()
                        on:input=move |ev| handoff_cwd.set(event_target_value(&ev)) />
                    <button type="button" on:click=hand_off>"Start conversation"</button>
                </div>
            </Show>
            <CreateForm
                create_draft=create_draft
                create_error=create_error
                creating=creating
                brains=brains
                on_create=Callback::new(create)
            />
            <p role="status">{move || status.get()}</p>
            <AssistantsSection ctx=ctx />
            <PushToggle ctx=ctx />
            <TimelineList agent=Signal::derive(move || selected.get()) state=timeline />
        </section>
    }
}

/// The create form for a new personal agent (`POST personal/create`, audit 06 F04): name, persona, rules
/// and brain in its own draft, so it never clobbers the edit form above. Extracted from [`PersonalPane`]
/// to keep that component readable.
#[component]
fn CreateForm(
    create_draft: RwSignal<PersonaDraft>,
    create_error: RwSignal<Option<&'static str>>,
    creating: RwSignal<bool>,
    brains: Memo<Vec<String>>,
    on_create: Callback<()>,
) -> impl IntoView {
    view! {
        <section class="personal-create" aria-labelledby="personal-create-title">
            <h3 id="personal-create-title">"New personal agent"</h3>
            <label for="personal-create-name">"Name"</label>
            <input id="personal-create-name" type="text" prop:value=move || create_draft.with(|d| d.name.clone())
                on:input=move |ev| create_draft.update(|d| d.name = event_target_value(&ev)) />
            <label for="personal-create-persona">"Persona"</label>
            <textarea id="personal-create-persona" maxlength="4000" prop:value=move || create_draft.with(|d| d.persona.clone())
                on:input=move |ev| create_draft.update(|d| d.persona = event_target_value(&ev))></textarea>
            <label for="personal-create-rules">"Rules, one per line"</label>
            <textarea id="personal-create-rules" prop:value=move || create_draft.with(|d| d.rules.clone())
                on:input=move |ev| create_draft.update(|d| d.rules = event_target_value(&ev))></textarea>
            <label for="personal-create-brain">"Brain agent"</label>
            <select id="personal-create-brain" on:change=move |ev| {
                let value = event_target_value(&ev);
                create_draft.update(|d| d.brain_agent_id = value);
            }>
                {move || brains.get().into_iter().map(|id| {
                    let value = id.clone();
                    let selected_now = move || create_draft.with(|d| d.brain_agent_id == value);
                    let label = id.clone();
                    view! { <option value=id selected=selected_now>{label}</option> }
                }).collect_view()}
            </select>
            <p role="alert">{move || create_error.get().unwrap_or("")}</p>
            <button type="button" disabled=move || creating.get() on:click=move |_| on_create.run(())>
                {move || if creating.get() { "Creating…" } else { "Create personal agent" }}
            </button>
        </section>
    }
}
