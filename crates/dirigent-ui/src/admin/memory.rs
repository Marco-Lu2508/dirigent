//! The memory page: the agent's MEMORY and USER entries with their character budgets, and edit and delete per entry.
//!
//! The view models (budget text, request building, validation) are pure and tested natively. A stale entry id comes
//! back as a conflict, which the page shows through [`super::error_text`].

use dirigent_protocol::api::{AdminRef, MemoryDeleteRequest, MemorySaveRequest};
use dirigent_protocol::routes::{ADMIN_MEMORY, ADMIN_MEMORY_DELETE, ADMIN_MEMORY_SAVE};
use dirigent_types::{AgentId, MemoryEntry, MemoryLimit, MemoryScope, MemorySnapshot};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{error_text, send};
use crate::app::Ctx;

/// Heading of one memory.
#[must_use]
pub fn scope_label(scope: MemoryScope) -> &'static str {
    match scope {
        MemoryScope::Agent => "MEMORY",
        MemoryScope::User => "USER",
        MemoryScope::Other => "Other",
    }
}

/// The budget line of one memory, for example `1200 / 2200 characters`.
#[must_use]
pub fn budget_text(limit: &MemoryLimit) -> String {
    format!("{} / {} characters", limit.used_chars, limit.max_chars)
}

/// True when the memory uses more than its budget allows, so the page can warn before the agent refuses a save.
#[must_use]
pub fn over_budget(limit: &MemoryLimit) -> bool {
    limit.used_chars > limit.max_chars
}

/// Entries of one memory, in the agent's order.
#[must_use]
pub fn entries_of(snapshot: &MemorySnapshot, scope: MemoryScope) -> Vec<MemoryEntry> {
    snapshot.entries.iter().filter(|e| e.scope == scope).cloned().collect()
}

/// The request that saves an edited entry.
///
/// # Errors
///
/// Returns a message for the user when the text is blank; the agent does not store empty entries.
pub fn save_request(agent: &AgentId, entry_id: &str, text: &str) -> Result<MemorySaveRequest, String> {
    if text.trim().is_empty() {
        return Err("A memory entry cannot be empty.".to_owned());
    }
    Ok(MemorySaveRequest {
        agent_id: agent.clone(),
        profile: None,
        entry_id: entry_id.to_owned(),
        text: text.to_owned(),
    })
}

/// The request that deletes an entry.
#[must_use]
pub fn delete_request(agent: &AgentId, entry_id: &str) -> MemoryDeleteRequest {
    MemoryDeleteRequest { agent_id: agent.clone(), profile: None, entry_id: entry_id.to_owned() }
}

/// The page's list request.
#[must_use]
pub fn list_request(agent: &AgentId) -> AdminRef {
    AdminRef { agent_id: agent.clone(), profile: None }
}

/// Memory page: both memories with their budgets, and an edit and delete action per entry.
// Leptos component props must be owned values, so the by-value `agent` is intentional.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn MemoryPage(ctx: Ctx, agent: AgentId) -> impl IntoView {
    let snapshot = RwSignal::new(MemorySnapshot::default());
    let editing = RwSignal::new(None::<String>);
    let draft = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);

    let reload = {
        let agent = agent.clone();
        move || {
            let agent = agent.clone();
            spawn_local(async move {
                match send::<_, MemorySnapshot>(ctx, ADMIN_MEMORY, &list_request(&agent)).await {
                    Ok(next) => snapshot.set(next),
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };
    reload();

    let save = {
        let agent = agent.clone();
        let reload = reload.clone();
        move |entry_id: String| {
            let text = draft.get_untracked();
            let request = match save_request(&agent, &entry_id, &text) {
                Ok(request) => request,
                Err(message) => {
                    error.set(Some(message));
                    return;
                }
            };
            let reload = reload.clone();
            spawn_local(async move {
                match send::<_, MemorySnapshot>(ctx, ADMIN_MEMORY_SAVE, &request).await {
                    Ok(next) => {
                        snapshot.set(next);
                        editing.set(None);
                        error.set(None);
                    }
                    Err(err) => {
                        error.set(Some(error_text(&err)));
                        reload();
                    }
                }
            });
        }
    };

    let delete = {
        let agent = agent.clone();
        move |entry_id: String| {
            let request = delete_request(&agent, &entry_id);
            spawn_local(async move {
                match send::<_, MemorySnapshot>(ctx, ADMIN_MEMORY_DELETE, &request).await {
                    Ok(next) => snapshot.set(next),
                    Err(err) => error.set(Some(error_text(&err))),
                }
            });
        }
    };

    view! {
        <div class="admin-memory">
            {move || error.get().map(|message| view! { <p class="admin-error" role="alert">{message}</p> })}
            {[MemoryScope::Agent, MemoryScope::User]
                .into_iter()
                .map(|scope| {
                    let save = save.clone();
                    let delete = delete.clone();
                    view! {
                        <section class="admin-memory-scope" aria-label=scope_label(scope)>
                            <h3>{scope_label(scope)}</h3>
                            {move || {
                                snapshot
                                    .get()
                                    .limits
                                    .iter()
                                    .find(|l| l.scope == scope)
                                    .map(|limit| {
                                        let text = budget_text(limit);
                                        let warn = over_budget(limit);
                                        view! { <p class="admin-budget" class:over=warn>{text}</p> }
                                    })
                            }}
                            <ul>
                                {move || {
                                    entries_of(&snapshot.get(), scope)
                                        .into_iter()
                                        .map(|entry| {
                                            let id = entry.id.clone();
                                            let edit_id = entry.id.clone();
                                            let save_id = entry.id.clone();
                                            let delete = delete.clone();
                                            let save = save.clone();
                                            let text = entry.text.clone();
                                            view! {
                                                <li>
                                                    {move || {
                                                        if editing.get().as_deref() == Some(id.as_str()) {
                                                            let save_id = save_id.clone();
                                                            let save = save.clone();
                                                            view! {
                                                                <textarea
                                                                    aria-label="Entry text"
                                                                    prop:value=move || draft.get()
                                                                    on:input=move |ev| draft.set(event_target_value(&ev))
                                                                ></textarea>
                                                                <button on:click=move |_| save(save_id.clone())>"Save"</button>
                                                            }
                                                                .into_any()
                                                        } else {
                                                            let text = text.clone();
                                                            let edit_id = edit_id.clone();
                                                            let delete_id = edit_id.clone();
                                                            let delete = delete.clone();
                                                            view! {
                                                                <span>{text.clone()}</span>
                                                                <button on:click=move |_| {
                                                                    draft.set(text.clone());
                                                                    editing.set(Some(edit_id.clone()));
                                                                }>"Edit"</button>
                                                                <button on:click=move |_| delete(delete_id.clone())>"Delete"</button>
                                                            }
                                                                .into_any()
                                                        }
                                                    }}
                                                </li>
                                            }
                                        })
                                        .collect_view()
                                }}
                            </ul>
                        </section>
                    }
                })
                .collect_view()}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, scope: MemoryScope) -> MemoryEntry {
        MemoryEntry { id: id.to_owned(), scope, text: format!("text {id}") }
    }

    #[test]
    fn budget_text_shows_used_and_allowed_characters() {
        let limit = MemoryLimit { scope: MemoryScope::Agent, used_chars: 1200, max_chars: 2200 };
        assert_eq!(budget_text(&limit), "1200 / 2200 characters");
        assert!(!over_budget(&limit));
        assert!(over_budget(&MemoryLimit { scope: MemoryScope::User, used_chars: 2301, max_chars: 2200 }));
    }

    #[test]
    fn entries_are_split_by_memory_and_keep_the_agents_order() {
        let snapshot = MemorySnapshot {
            entries: vec![
                entry("a1", MemoryScope::Agent),
                entry("u1", MemoryScope::User),
                entry("a2", MemoryScope::Agent),
            ],
            limits: vec![],
        };
        let agent: Vec<String> =
            entries_of(&snapshot, MemoryScope::Agent).into_iter().map(|e| e.id).collect();
        let user: Vec<String> = entries_of(&snapshot, MemoryScope::User).into_iter().map(|e| e.id).collect();
        assert_eq!(agent, vec!["a1", "a2"]);
        assert_eq!(user, vec!["u1"]);
    }

    #[test]
    fn save_builds_the_request_and_rejects_blank_text() {
        let agent = AgentId::new("hermes");
        assert!(save_request(&agent, "a1", "  ").is_err());
        let req = save_request(&agent, "a1", "likes tea").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(req.entry_id, "a1");
        assert_eq!(req.text, "likes tea");
    }

    #[test]
    fn delete_names_the_entry_and_the_agent() {
        let req = delete_request(&AgentId::new("hermes"), "u1");
        assert_eq!(req.entry_id, "u1");
        assert_eq!(req.agent_id, AgentId::new("hermes"));
    }
}
