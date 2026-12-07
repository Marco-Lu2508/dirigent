//! Admin pages for each Hermes agent: skills, memory, schedules and profiles.
//!
//! Each page has pure view models (tested natively) and a Leptos component that wires signals to the `admin/*`
//! routes. Dirigent never edits an agent's files; every write goes through the server to the agent's driver.
//! Pages act on the agent's default profile; per-profile selection comes with the profile picker.

pub mod memory;
pub mod profiles;
pub mod schedules;
pub mod skills;

use dirigent_types::{AgentId, AgentInfo};
use leptos::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::api::{CommandError, post};
use crate::app::Ctx;

/// The four admin pages, in tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// Skills and their editor.
    Skills,
    /// MEMORY and USER entries with their budgets.
    Memory,
    /// Scheduled jobs and their runs.
    Schedules,
    /// Profiles.
    Profiles,
}

/// Every tab in display order.
pub const TABS: [Tab; 4] = [Tab::Skills, Tab::Memory, Tab::Schedules, Tab::Profiles];

impl Tab {
    /// Label shown on the tab.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Skills => "Skills",
            Self::Memory => "Memory",
            Self::Schedules => "Schedules",
            Self::Profiles => "Profiles",
        }
    }
}

/// Where the arrow and Home/End keys move the selection of the tab list (WAI-ARIA tabs pattern).
///
/// Left and Right wrap around; Home and End jump to the first and last tab. Any other key moves nothing.
#[must_use]
pub fn next_tab(current: Tab, key: &str) -> Option<Tab> {
    let index = TABS.iter().position(|tab| *tab == current)?;
    let last = TABS.len() - 1;
    let next = match key {
        "ArrowRight" => {
            if index == last {
                0
            } else {
                index + 1
            }
        }
        "ArrowLeft" => {
            if index == 0 {
                last
            } else {
                index - 1
            }
        }
        "Home" => 0,
        "End" => last,
        _ => return None,
    };
    TABS.get(next).copied()
}

/// The row an arrow, Home or End key moves to in a list of `len` rows, or `None` when the key moves nothing.
///
/// Up and Down stop at the ends; Home and End jump to the first and last row. An empty list has no target.
#[must_use]
pub fn next_index(current: usize, len: usize, key: &str) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    match key {
        "ArrowDown" => Some((current + 1).min(last)),
        "ArrowUp" => Some(current.saturating_sub(1)),
        "Home" => Some(0),
        "End" => Some(last),
        _ => None,
    }
}

/// Text shown to the user for a failed admin request. Maps the status codes the admin routes use; never includes
/// request bodies or secrets.
#[must_use]
pub fn error_text(err: &CommandError) -> String {
    match err.status {
        401 => "This browser is not paired any more. Pair it again to manage the agent.".to_owned(),
        404 => "That item no longer exists. Reload the page.".to_owned(),
        409 => "It was changed elsewhere, so it was not saved. Reload and try again.".to_owned(),
        503 => format!("The agent is not reachable. {}", err.message),
        _ => err.message.clone(),
    }
}

/// Sends an admin request with the CSRF token of the page. Failures are returned for [`error_text`].
///
/// # Errors
///
/// Returns [`CommandError`] for transport failures, non-2xx responses and undecodable bodies.
pub async fn send<B, R>(ctx: Ctx, path: &str, body: &B) -> Result<R, CommandError>
where
    B: Serialize + ?Sized,
    R: DeserializeOwned,
{
    let csrf = ctx.csrf.get_untracked();
    post(path, Some(csrf.as_str()), body).await
}

/// The agent the admin page opens on: the first configured one. `None` when no agent is configured.
#[must_use]
pub fn default_agent(agents: &[AgentInfo]) -> Option<AgentId> {
    agents.first().map(|agent| agent.id.clone())
}

/// Admin page: an agent picker and the four admin tabs for the chosen agent.
#[component]
pub fn AdminPage(ctx: Ctx) -> impl IntoView {
    let agent = RwSignal::new(None::<AgentId>);
    let tab = RwSignal::new(Tab::Skills);
    // The agent list is read through `with`, and the chosen id through a memo: reading `ctx.state.get()` whole made the
    // page below depend on the entire app state, so every event (each log line, including the warning one failed admin
    // request produces) rebuilt the page, which sent the request again: a loop of 40 requests per second in a browser.
    let agents = move || ctx.state.with(|state| state.agents.clone());
    let chosen_memo =
        Memo::new(move |_| agent.get().or_else(|| ctx.state.with(|state| default_agent(&state.agents))));
    let chosen = move || chosen_memo.get();

    view! {
        <section class="admin" aria-label="Admin">
            <h2>"Admin"</h2>
            <label class="admin-agent">
                "Agent "
                <select
                    on:change=move |ev| {
                        let value = event_target_value(&ev);
                        agent.set(agents().into_iter().find(|a| a.id.as_str() == value).map(|a| a.id));
                    }
                >
                    {move || {
                        let current = chosen();
                        agents()
                            .into_iter()
                            .map(|a| {
                                let selected = current.as_ref() == Some(&a.id);
                                let value = a.id.as_str().to_owned();
                                view! { <option value=value selected=selected>{a.name.clone()}</option> }
                            })
                            .collect_view()
                    }}
                </select>
            </label>
            <div role="tablist" aria-label="Admin pages" class="admin-tabs">
                {TABS
                    .iter()
                    .map(|t| {
                        let t = *t;
                        view! {
                            <button
                                role="tab"
                                id=format!("admin-tab-{}", t.label().to_lowercase())
                                aria-selected=move || (tab.get() == t).to_string()
                                tabindex=move || if tab.get() == t { "0" } else { "-1" }
                                on:click=move |_| tab.set(t)
                                on:keydown=move |ev| {
                                    if let Some(next) = next_tab(t, &ev.key()) {
                                        ev.prevent_default();
                                        tab.set(next);
                                    }
                                }
                            >
                                {t.label()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            {move || {
                let Some(id) = chosen() else {
                    return view! { <p class="muted empty">"No agent is configured."</p> }.into_any();
                };
                match tab.get() {
                    Tab::Skills => view! { <skills::SkillsPage ctx=ctx agent=id /> }.into_any(),
                    Tab::Memory => view! { <memory::MemoryPage ctx=ctx agent=id /> }.into_any(),
                    Tab::Schedules => view! { <schedules::SchedulesPage ctx=ctx agent=id /> }.into_any(),
                    Tab::Profiles => view! { <profiles::ProfilesPage ctx=ctx agent=id /> }.into_any(),
                }
            }}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_and_left_wrap_around_the_tab_list() {
        assert_eq!(next_tab(Tab::Skills, "ArrowRight"), Some(Tab::Memory));
        assert_eq!(next_tab(Tab::Profiles, "ArrowRight"), Some(Tab::Skills));
        assert_eq!(next_tab(Tab::Skills, "ArrowLeft"), Some(Tab::Profiles));
        assert_eq!(next_tab(Tab::Memory, "ArrowLeft"), Some(Tab::Skills));
    }

    #[test]
    fn home_and_end_jump_to_the_ends() {
        assert_eq!(next_tab(Tab::Schedules, "Home"), Some(Tab::Skills));
        assert_eq!(next_tab(Tab::Skills, "End"), Some(Tab::Profiles));
    }

    #[test]
    fn list_arrows_stop_at_the_ends_and_home_end_jump() {
        assert_eq!(next_index(0, 3, "ArrowDown"), Some(1));
        assert_eq!(next_index(2, 3, "ArrowDown"), Some(2));
        assert_eq!(next_index(1, 3, "ArrowUp"), Some(0));
        assert_eq!(next_index(0, 3, "ArrowUp"), Some(0));
        assert_eq!(next_index(1, 3, "End"), Some(2));
        assert_eq!(next_index(2, 3, "Home"), Some(0));
        assert_eq!(next_index(1, 3, "x"), None);
        assert_eq!(next_index(0, 0, "ArrowDown"), None);
    }

    #[test]
    fn other_keys_move_nothing() {
        assert_eq!(next_tab(Tab::Memory, "Enter"), None);
        assert_eq!(next_tab(Tab::Memory, "a"), None);
    }

    #[test]
    fn error_text_maps_the_admin_status_codes() {
        let err = |status, message: &str| CommandError { status, message: message.to_owned() };
        assert!(error_text(&err(409, "x")).starts_with("It was changed elsewhere"));
        assert!(error_text(&err(404, "x")).starts_with("That item no longer exists"));
        assert!(error_text(&err(401, "x")).contains("not paired"));
        assert_eq!(
            error_text(&err(503, "Hermes is not running.")),
            "The agent is not reachable. Hermes is not running."
        );
        assert_eq!(error_text(&err(500, "boom")), "boom");
    }

    #[test]
    fn default_agent_is_the_first_configured_one() {
        assert_eq!(default_agent(&[]), None);
    }
}
