//! The roster: every session of an agent's service, including ones started elsewhere, below the session list.

use std::collections::{HashMap, HashSet};

use dirigent_protocol::api::{AdminRef, RosterResponse};
use dirigent_protocol::routes;
use dirigent_types::{AgentFeature, AgentId, RosterEntry, RosterStatus, SessionId};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::actions::open;
use crate::app::Ctx;
use crate::panels::call;

/// Folds one roster update in: `resync` replaces the list, `removed` keys go, `changed` entries replace the entry
/// with the same key or are added.
pub fn fold_roster(roster: &mut Vec<RosterEntry>, changed: &[RosterEntry], removed: &[String], resync: bool) {
    if resync {
        roster.clear();
    }
    roster.retain(|entry| !removed.contains(&entry.key));
    for entry in changed {
        match roster.iter_mut().find(|known| known.key == entry.key) {
            Some(known) => known.clone_from(entry),
            None => roster.push(entry.clone()),
        }
    }
}

/// One row of the roster, computed without the DOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterRow {
    /// Roster key.
    pub key: String,
    /// Nesting level; 0 at the root.
    pub depth: usize,
    /// Name, with what it is doing when known.
    pub title: String,
    /// Status in words.
    pub status: &'static str,
    /// Badge class for the status.
    pub badge: &'static str,
    /// The Dirigent session bound to it; the row opens it.
    pub session: Option<SessionId>,
    /// Not loaded in the agent.
    pub inactive: bool,
}

/// The rows to show: a depth-first walk of the tree linked by `parent_key`, where each group of siblings lists
/// loaded entries before inactive ones and otherwise keeps the agent's order.
#[must_use]
pub fn roster_rows(entries: &[RosterEntry]) -> Vec<RosterRow> {
    let index: HashMap<&str, usize> =
        entries.iter().enumerate().rev().map(|(i, e)| (e.key.as_str(), i)).collect();
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, entry) in entries.iter().enumerate() {
        let parent = entry.parent_key.as_deref().and_then(|key| index.get(key).copied()).filter(|&p| p != i);
        children.entry(parent).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&i| (entries[i].status == RosterStatus::Inactive, i));
    }
    let roots = children.get(&None).cloned().unwrap_or_default();
    let stranded: Vec<usize> = (0..entries.len()).filter(|i| !roots.contains(i)).collect();
    let mut rows = Vec::with_capacity(entries.len());
    let mut seen = HashSet::new();
    for root in roots.into_iter().chain(stranded) {
        let mut stack = vec![(root, 0_usize)];
        while let Some((i, depth)) = stack.pop() {
            if !seen.insert(i) {
                continue;
            }
            rows.push(row_for(&entries[i], depth));
            if let Some(kids) = children.get(&Some(i)) {
                stack.extend(kids.iter().rev().map(|&kid| (kid, depth + 1)));
            }
        }
    }
    rows
}

fn row_for(entry: &RosterEntry, depth: usize) -> RosterRow {
    let (status, badge) = match entry.status {
        RosterStatus::Running => ("running", "badge-accent"),
        RosterStatus::Idle => ("idle", "badge-ok"),
        RosterStatus::Inactive => ("inactive", "badge-muted"),
        RosterStatus::Other => ("unknown", "badge-muted"),
    };
    let title = if entry.activity.is_empty() {
        entry.name.clone()
    } else {
        format!("{}: {}", entry.name, entry.activity)
    };
    RosterRow {
        key: entry.key.clone(),
        depth,
        title,
        status,
        badge,
        session: entry.session.clone(),
        inactive: entry.status == RosterStatus::Inactive,
    }
}

/// Asks each agent that offers a roster for its current entries, and replaces what the UI holds for it.
fn load(ctx: Ctx, agent_id: AgentId) {
    spawn_local(async move {
        let body = AdminRef { agent_id: agent_id.clone(), profile: None };
        if let Some(response) = call::<_, RosterResponse>(ctx, routes::ADMIN_ROSTER, &body).await {
            ctx.state.update(|s| {
                fold_roster(s.catalog.roster.entry(agent_id).or_default(), &response.entries, &[], true);
            });
        }
    });
}

/// Roster section. Lists the roster entries of every agent that offers one, or an empty state.
#[component]
pub fn Roster(ctx: Ctx) -> impl IntoView {
    let with_roster = Memo::new(move |_| {
        ctx.state.with(|s| {
            s.agents
                .iter()
                .filter(|a| {
                    a.runtime
                        .as_ref()
                        .is_some_and(|r| r.connected && r.features.contains(&AgentFeature::Roster))
                })
                .map(|a| a.id.clone())
                .collect::<Vec<_>>()
        })
    });
    Effect::new(move |_| {
        for id in with_roster.get() {
            load(ctx, id);
        }
    });
    let rows = move || {
        ctx.state.with(|s| {
            let mut ids: Vec<&AgentId> = s.catalog.roster.keys().collect();
            ids.sort_by_key(ToString::to_string);
            ids.into_iter().flat_map(|id| roster_rows(&s.catalog.roster[id])).collect::<Vec<_>>()
        })
    };
    view! {
        <section class="roster" aria-label="Roster">
            <h2>"Roster"</h2>
            {move || (rows().is_empty()).then(|| view! { <p class="muted empty">"No sessions in the roster."</p> }.into_any())}
            <ul class="roster-list">
                {move || rows().into_iter().map(|row| roster_item(ctx, row).into_any()).collect_view()}
            </ul>
        </section>
    }
}

#[allow(clippy::needless_pass_by_value)] // The `For` child closure must own the row it renders.
fn roster_item(ctx: Ctx, row: RosterRow) -> impl IntoView {
    let label = format!("{}, {}", row.title, row.status);
    let body = match row.session.clone() {
        Some(session) => view! {
            <button type="button" class="roster-open" aria-label=format!("Open {label}")
                on:click=move |_| open(ctx, session.clone())>{row.title.clone()}</button>
        }
        .into_any(),
        None => view! { <span class="roster-name">{row.title.clone()}</span> }.into_any(),
    };
    view! {
        <li class="roster-row" class:inactive=row.inactive style=format!("margin-left: {}rem", row.depth)>
            {body}
            <span class=format!("badge {}", row.badge)>{row.status}</span>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, parent: Option<&str>, status: RosterStatus) -> RosterEntry {
        RosterEntry {
            key: key.into(),
            name: key.to_uppercase(),
            status,
            activity: String::new(),
            cwd: None,
            parent_key: parent.map(Into::into),
            depth: 0,
            model: None,
            last_activity_at_ms: None,
            handle: None,
            resume_path: None,
            session: None,
        }
    }

    fn keys(rows: &[RosterRow]) -> Vec<(&str, usize)> {
        rows.iter().map(|r| (r.key.as_str(), r.depth)).collect()
    }

    #[test]
    fn reducer_handles_changed_removed_and_resync() {
        let mut roster = Vec::new();
        fold_roster(
            &mut roster,
            &[entry("a", None, RosterStatus::Idle), entry("b", None, RosterStatus::Idle)],
            &[],
            false,
        );
        assert_eq!(roster.len(), 2);
        // A changed entry replaces the one with its key, in place.
        fold_roster(&mut roster, &[entry("a", None, RosterStatus::Running)], &[], false);
        assert_eq!((roster.len(), roster[0].status), (2, RosterStatus::Running));
        fold_roster(&mut roster, &[], &["b".to_owned()], false);
        assert_eq!(roster.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["a"]);
        // Resync replaces everything, even keys the update does not mention.
        fold_roster(&mut roster, &[entry("c", None, RosterStatus::Idle)], &[], true);
        assert_eq!(roster.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["c"]);
    }

    #[test]
    fn inactive_rows_are_grouped_last_and_children_nest() {
        let rows = roster_rows(&[
            entry("old", None, RosterStatus::Inactive),
            entry("live", None, RosterStatus::Running),
            entry("kid", Some("live"), RosterStatus::Idle),
            entry("dead-kid", Some("live"), RosterStatus::Inactive),
            entry("idle", None, RosterStatus::Idle),
        ]);
        assert_eq!(keys(&rows), [("live", 0), ("kid", 1), ("dead-kid", 1), ("idle", 0), ("old", 0)]);
        assert!(rows[4].inactive && !rows[0].inactive);
    }

    #[test]
    fn cycles_and_unknown_parents_do_not_hide_rows() {
        let rows = roster_rows(&[
            entry("x", Some("y"), RosterStatus::Idle),
            entry("y", Some("x"), RosterStatus::Idle),
            entry("o", Some("missing"), RosterStatus::Idle),
        ]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].key, "o");
    }

    #[test]
    fn activity_is_part_of_the_title() {
        let mut busy = entry("a", None, RosterStatus::Running);
        busy.activity = "editing".into();
        assert_eq!(roster_rows(&[busy])[0].title, "A: editing");
    }
}
