//! The profiles page: the agent's profiles, with create, rename and delete. Delete asks for confirmation first.
//!
//! The view models (name checks, request building, the confirmation text) are pure and tested natively; the component
//! only wires signals to the `admin/profile*` routes.

use dirigent_protocol::api::{Ack, AdminRef, ProfileDeleteRequest, ProfileSaveRequest, ProfilesResponse};
use dirigent_protocol::routes::{ADMIN_PROFILE_DELETE, ADMIN_PROFILE_SAVE, ADMIN_PROFILES};
use dirigent_types::{AgentId, AgentProfile};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{error_text, send};
use crate::app::Ctx;

/// What the form is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Create a new profile.
    Create,
    /// Rename the profile called `previous`.
    Rename {
        /// The profile's current name.
        previous: String,
    },
}

/// Checks a profile name: it is required, has no surrounding spaces and no `/` (the agent uses it in paths).
///
/// # Errors
///
/// Returns a message for the user when the name is empty or contains a `/`.
pub fn check_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Enter a profile name.".to_owned());
    }
    if trimmed.contains('/') {
        return Err("A profile name cannot contain a slash.".to_owned());
    }
    Ok(trimmed.to_owned())
}

/// The request that creates or renames a profile, from the form's mode and the typed name.
///
/// # Errors
///
/// Returns the name check's message when the name is not usable.
pub fn save_request(
    agent: &AgentId,
    mode: &Mode,
    name: &str,
    description: Option<&str>,
) -> Result<ProfileSaveRequest, String> {
    let name = check_name(name)?;
    let previous_name = match mode {
        Mode::Create => None,
        Mode::Rename { previous } => Some(previous.clone()),
    };
    Ok(ProfileSaveRequest {
        agent_id: agent.clone(),
        name,
        previous_name,
        description: description.map(str::trim).filter(|d| !d.is_empty()).map(str::to_owned),
    })
}

/// The request that deletes a profile. Only sent after the user has confirmed it.
#[must_use]
pub fn delete_request(agent: &AgentId, profile: &AgentProfile) -> ProfileDeleteRequest {
    ProfileDeleteRequest { agent_id: agent.clone(), name: profile.name.clone() }
}

/// The question shown before a delete. The default profile is named as such, because the agent falls back to it.
#[must_use]
pub fn delete_question(profile: &AgentProfile) -> String {
    if profile.is_default {
        format!(
            "Delete the default profile “{}”? Sessions that name it will need another profile.",
            profile.name
        )
    } else {
        format!("Delete the profile “{}”? Its settings are removed for good.", profile.name)
    }
}

/// The page's list request.
#[must_use]
pub fn list_request(agent: &AgentId) -> AdminRef {
    AdminRef { agent_id: agent.clone(), profile: None }
}

/// Profiles page: the list, the create/rename form and the delete confirmation.
// Leptos component props must be owned values, so the by-value `agent` is intentional.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn ProfilesPage(ctx: Ctx, agent: AgentId) -> impl IntoView {
    let profiles = RwSignal::new(Vec::<AgentProfile>::new());
    let mode = RwSignal::new(Mode::Create);
    let name = RwSignal::new(String::new());
    let description = RwSignal::new(String::new());
    let pending_delete = RwSignal::new(None::<AgentProfile>);
    let error = RwSignal::new(None::<String>);

    let agent_list = agent.clone();
    spawn_local(async move {
        match send::<_, ProfilesResponse>(ctx, ADMIN_PROFILES, &list_request(&agent_list)).await {
            Ok(response) => profiles.set(response.profiles),
            Err(err) => error.set(Some(error_text(&err))),
        }
    });

    let submit = {
        let agent = agent.clone();
        move |()| {
            let request = match save_request(
                &agent,
                &mode.get_untracked(),
                &name.get_untracked(),
                Some(description.get_untracked().as_str()),
            ) {
                Ok(request) => request,
                Err(message) => {
                    error.set(Some(message));
                    return;
                }
            };
            let agent = agent.clone();
            spawn_local(async move {
                match send::<_, AgentProfile>(ctx, ADMIN_PROFILE_SAVE, &request).await {
                    Ok(_) => {
                        mode.set(Mode::Create);
                        name.set(String::new());
                        description.set(String::new());
                        error.set(None);
                        if let Ok(response) =
                            send::<_, ProfilesResponse>(ctx, ADMIN_PROFILES, &list_request(&agent)).await
                        {
                            profiles.set(response.profiles);
                        }
                    }
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    let confirm_delete = {
        let agent = agent.clone();
        move |_| {
            let Some(profile) = pending_delete.get_untracked() else { return };
            let request = delete_request(&agent, &profile);
            let agent = agent.clone();
            pending_delete.set(None);
            spawn_local(async move {
                match send::<_, Ack>(ctx, ADMIN_PROFILE_DELETE, &request).await {
                    Ok(_) => {
                        match send::<_, ProfilesResponse>(ctx, ADMIN_PROFILES, &list_request(&agent)).await {
                            Ok(response) => profiles.set(response.profiles),
                            Err(err) => error.set(Some(error_text(&err))),
                        }
                    }
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    view! {
        <div class="admin-profiles">
            {move || error.get().map(|message| view! { <p class="admin-error" role="alert">{message}</p> })}
            <ul class="admin-list" aria-label="Profiles">
                {move || {
                    profiles
                        .get()
                        .into_iter()
                        .map(|profile| {
                            let rename = profile.clone();
                            let delete = profile.clone();
                            view! {
                                <li>
                                    <span>{profile.name.clone()}</span>
                                    {profile.is_default.then(|| view! { <span class="muted">" (default)"</span> })}
                                    {profile.description.clone().map(|d| view! { <p class="muted">{d}</p> })}
                                    <button on:click=move |_| {
                                        name.set(rename.name.clone());
                                        description.set(rename.description.clone().unwrap_or_default());
                                        mode.set(Mode::Rename { previous: rename.name.clone() });
                                    }>"Rename"</button>
                                    <button on:click=move |_| pending_delete.set(Some(delete.clone()))>"Delete"</button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
            {move || {
                pending_delete
                    .get()
                    .map(|profile| {
                        view! {
                            <div class="admin-confirm" role="alertdialog" aria-modal="true">
                                <p>{delete_question(&profile)}</p>
                                <button on:click=confirm_delete.clone()>"Delete profile"</button>
                                <button on:click=move |_| pending_delete.set(None)>"Keep it"</button>
                            </div>
                        }
                    })
            }}
            <form class="admin-profile-form" on:submit={
                let submit = submit.clone();
                move |ev| {
                    ev.prevent_default();
                    submit(());
                }
            }>
                <label>"Name " <input type="text" prop:value=move || name.get()
                    on:input=move |ev| name.set(event_target_value(&ev)) /></label>
                <label>"Description " <input type="text" prop:value=move || description.get()
                    on:input=move |ev| description.set(event_target_value(&ev)) /></label>
                <button type="submit">{move || match mode.get() {
                    Mode::Create => "Create profile",
                    Mode::Rename { .. } => "Save name",
                }}</button>
            </form>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str, is_default: bool) -> AgentProfile {
        AgentProfile { name: name.to_owned(), is_default, description: None, model: None }
    }

    #[test]
    fn names_are_trimmed_and_must_not_be_blank_or_contain_a_slash() {
        assert_eq!(check_name("  coder "), Ok("coder".to_owned()));
        assert!(check_name("   ").is_err());
        assert!(check_name("a/b").is_err());
    }

    #[test]
    fn create_sends_no_previous_name_and_rename_sends_it() {
        let agent = AgentId::new("hermes");
        let create = save_request(&agent, &Mode::Create, "coder", None).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(create.previous_name, None);
        let rename = Mode::Rename { previous: "coder".into() };
        let req = save_request(&agent, &rename, "dev", Some(" ")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(req.previous_name.as_deref(), Some("coder"));
        assert_eq!(req.name, "dev");
        assert_eq!(req.description, None);
    }

    #[test]
    fn delete_names_the_profile_and_the_question_warns_about_the_default() {
        let req = delete_request(&AgentId::new("hermes"), &profile("coder", false));
        assert_eq!(req.name, "coder");
        assert!(delete_question(&profile("coder", false)).contains("removed for good"));
        assert!(delete_question(&profile("main", true)).contains("default profile"));
    }
}
