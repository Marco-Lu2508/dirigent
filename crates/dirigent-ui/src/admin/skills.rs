//! The skills page: skills grouped by category, an enable toggle per skill and an editor with the Markdown preview.
//!
//! The view models (grouping, request building, validation) are pure and tested natively; the component only wires
//! signals to the `admin/skill*` routes.

use std::collections::BTreeMap;

use dirigent_protocol::api::{Ack, AdminRef, SkillRef, SkillSaveRequest, SkillToggleRequest, SkillsResponse};
use dirigent_protocol::routes::{ADMIN_SKILL, ADMIN_SKILL_SAVE, ADMIN_SKILL_TOGGLE, ADMIN_SKILLS};
use dirigent_types::{AgentId, SkillDocument, SkillSummary};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{error_text, next_index, send};
use crate::app::Ctx;
use crate::code_block::MarkdownBody;

/// Group label for skills without a category.
pub const UNCATEGORISED: &str = "Uncategorised";

/// Groups skills by category, categories in name order and skills by name inside each group. Blank categories are
/// grouped as [`UNCATEGORISED`].
#[must_use]
pub fn group_by_category(skills: &[SkillSummary]) -> Vec<(String, Vec<SkillSummary>)> {
    let mut groups: BTreeMap<String, Vec<SkillSummary>> = BTreeMap::new();
    for skill in skills {
        let key = skill
            .category
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .unwrap_or(UNCATEGORISED)
            .to_owned();
        groups.entry(key).or_default().push(skill.clone());
    }
    for list in groups.values_mut() {
        list.sort_by(|a, b| a.name.cmp(&b.name));
    }
    groups.into_iter().collect()
}

/// Why the toggle of `skill` cannot be used, or `None` when it can.
#[must_use]
pub fn toggle_blocked(skill: &SkillSummary) -> Option<&'static str> {
    skill.locked.then_some("The agent locks this skill, so it cannot be changed here.")
}

/// The request that flips `skill`'s enabled state.
#[must_use]
pub fn toggle_request(agent: &AgentId, skill: &SkillSummary) -> SkillToggleRequest {
    SkillToggleRequest {
        agent_id: agent.clone(),
        profile: None,
        skill_id: skill.id.clone(),
        enabled: !skill.enabled,
    }
}

/// The request that saves a skill's Markdown source.
///
/// # Errors
///
/// Returns a message for the user when the source is blank; the agent would reject an empty skill.
pub fn save_request(agent: &AgentId, skill_id: &str, content: &str) -> Result<SkillSaveRequest, String> {
    if content.trim().is_empty() {
        return Err("A skill cannot be empty.".to_owned());
    }
    Ok(SkillSaveRequest {
        agent_id: agent.clone(),
        profile: None,
        skill_id: skill_id.to_owned(),
        content: content.to_owned(),
    })
}

/// The page's list request.
#[must_use]
pub fn list_request(agent: &AgentId) -> AdminRef {
    AdminRef { agent_id: agent.clone(), profile: None }
}

/// The request that loads one skill's document.
#[must_use]
pub fn document_request(agent: &AgentId, skill_id: &str) -> SkillRef {
    SkillRef { agent_id: agent.clone(), profile: None, skill_id: skill_id.to_owned() }
}

/// Skill page: category groups with toggles, and the editor of the selected skill.
// Leptos component props must be owned values, so the by-value `agent` is intentional.
#[allow(clippy::needless_pass_by_value)]
// The page is one view tree: the list, the toggles and the editor share its signals. Splitting it would mean
// threading a dozen handles through new components.
#[allow(clippy::too_many_lines)]
#[component]
pub fn SkillsPage(ctx: Ctx, agent: AgentId) -> impl IntoView {
    let skills = RwSignal::new(Vec::<SkillSummary>::new());
    let selected = RwSignal::new(None::<String>);
    let document = RwSignal::new(None::<SkillDocument>);
    let draft = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let row_index = RwSignal::new(0_usize);

    let agent_for_load = agent.clone();
    spawn_local(async move {
        match send::<_, SkillsResponse>(ctx, ADMIN_SKILLS, &list_request(&agent_for_load)).await {
            Ok(response) => skills.set(response.skills),
            Err(err) => error.set(Some(error_text(&err))),
        }
    });

    let open = {
        let agent = agent.clone();
        move |id: String| {
            let agent = agent.clone();
            selected.set(Some(id.clone()));
            spawn_local(async move {
                let request = document_request(&agent, &id);
                match send::<_, SkillDocument>(ctx, ADMIN_SKILL, &request).await {
                    Ok(doc) => {
                        draft.set(doc.content.clone());
                        document.set(Some(doc));
                    }
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    let toggle = {
        let agent = agent.clone();
        move |skill: SkillSummary| {
            if let Some(reason) = toggle_blocked(&skill) {
                error.set(Some(reason.to_owned()));
                return;
            }
            let agent = agent.clone();
            spawn_local(async move {
                let request = toggle_request(&agent, &skill);
                match send::<_, Ack>(ctx, ADMIN_SKILL_TOGGLE, &request).await {
                    Ok(_) => {
                        match send::<_, SkillsResponse>(ctx, ADMIN_SKILLS, &list_request(&agent)).await {
                            Ok(response) => skills.set(response.skills),
                            Err(err) => error.set(Some(error_text(&err))),
                        }
                    }
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    let save = {
        let agent = agent.clone();
        move |_| {
            let Some(id) = selected.get_untracked() else { return };
            let text = draft.get_untracked();
            let request = match save_request(&agent, &id, &text) {
                Ok(request) => request,
                Err(message) => {
                    error.set(Some(message));
                    return;
                }
            };
            spawn_local(async move {
                match send::<_, SkillDocument>(ctx, ADMIN_SKILL_SAVE, &request).await {
                    Ok(doc) => {
                        draft.set(doc.content.clone());
                        document.set(Some(doc));
                        error.set(None);
                    }
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    view! {
        <div class="admin-skills">
            {move || error.get().map(|message| view! { <p class="admin-error" role="alert">{message}</p> })}
            <div class="admin-list" role="list" aria-label="Skills">
                {move || {
                    let rows: Vec<SkillSummary> = skills.get().into_iter().collect();
                    let len = rows.len();
                    group_by_category(&rows)
                        .into_iter()
                        .map(|(category, items)| {
                            let open = open.clone();
                            let toggle = toggle.clone();
                            view! {
                                <h3>{category}</h3>
                                <ul>
                                    {items
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, skill)| {
                                            let id = skill.id.clone();
                                            let toggle_skill = skill.clone();
                                            let open = open.clone();
                                            let toggle = toggle.clone();
                                            let locked = skill.locked;
                                            view! {
                                                <li>
                                                    <button
                                                        class="admin-open"
                                                        aria-current=move || {
                                                            (selected.get().as_deref() == Some(id.as_str())).to_string()
                                                        }
                                                        on:click={
                                                            let id = skill.id.clone();
                                                            move |_| open(id.clone())
                                                        }
                                                        on:keydown=move |ev| {
                                                            if let Some(next) = next_index(i, len, &ev.key()) {
                                                                ev.prevent_default();
                                                                row_index.set(next);
                                                            }
                                                        }
                                                    >
                                                        {skill.name.clone()}
                                                    </button>
                                                    <button
                                                        class="admin-toggle"
                                                        aria-pressed=skill.enabled.to_string()
                                                        disabled=locked
                                                        on:click=move |_| toggle(toggle_skill.clone())
                                                    >
                                                        {if skill.enabled { "On" } else { "Off" }}
                                                    </button>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                        })
                        .collect_view()
                }}
            </div>
            {move || {
                document
                    .get()
                    .map(|doc| {
                        view! {
                            <div class="admin-editor">
                                <label>
                                    "Source"
                                    <textarea
                                        rows="12"
                                        prop:value=move || draft.get()
                                        on:input=move |ev| draft.set(event_target_value(&ev))
                                    ></textarea>
                                </label>
                                <button on:click=save.clone()>"Save"</button>
                                <div class="admin-preview" aria-label="Preview">
                                    <MarkdownBody ctx=ctx text=doc.content.clone() complete=true />
                                </div>
                            </div>
                        }
                    })
            }}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(id: &str, category: Option<&str>, enabled: bool, locked: bool) -> SkillSummary {
        SkillSummary {
            id: id.to_owned(),
            name: id.rsplit('/').next().unwrap_or(id).to_owned(),
            category: category.map(str::to_owned),
            description: None,
            enabled,
            locked,
        }
    }

    #[test]
    fn skills_group_by_category_in_name_order_and_blank_goes_last_as_uncategorised() {
        let skills = vec![
            skill("ops/deploy", Some("ops"), true, false),
            skill("dev/rust", Some("dev"), true, false),
            skill("loose", None, false, false),
            skill("dev/go", Some("dev"), true, false),
            skill("dev/blank", Some("  "), true, false),
        ];
        let groups = group_by_category(&skills);
        let labels: Vec<&str> = groups.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, vec!["Uncategorised", "dev", "ops"]);
        let dev: Vec<&str> = groups[1].1.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(dev, vec!["go", "rust"]);
    }

    #[test]
    fn toggle_flips_the_enabled_state_and_names_the_agent() {
        let agent = AgentId::new("hermes");
        let req = toggle_request(&agent, &skill("dev/rust", Some("dev"), true, false));
        assert_eq!(req.skill_id, "dev/rust");
        assert!(!req.enabled);
        assert_eq!(req.agent_id, agent);
        assert_eq!(req.profile, None);
    }

    #[test]
    fn locked_skills_cannot_be_toggled() {
        assert!(toggle_blocked(&skill("a", None, true, true)).is_some());
        assert!(toggle_blocked(&skill("a", None, true, false)).is_none());
    }

    #[test]
    fn save_rejects_blank_source_and_builds_the_request_otherwise() {
        let agent = AgentId::new("hermes");
        assert!(save_request(&agent, "dev/rust", "   \n").is_err());
        let req = save_request(&agent, "dev/rust", "# Rust\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(req.content, "# Rust\n");
        assert_eq!(req.skill_id, "dev/rust");
    }
}
