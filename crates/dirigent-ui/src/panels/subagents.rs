//! The sub-agent tree of the open session: nested rows with steer, cancel and delete actions.

use std::collections::{HashMap, HashSet};

use dirigent_protocol::api::SubagentActionRequest;
use dirigent_protocol::routes;
use dirigent_types::{SubagentAction, SubagentInfo, SubagentStatus};
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;

use crate::app::Ctx;
use crate::panels::{fire, open_id, with_detail};

/// One row of the sub-agent tree, computed without the DOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRow {
    /// Sub-agent id.
    pub id: String,
    /// Nesting level; 0 at the root.
    pub depth: usize,
    /// Label if the agent gave one, otherwise its name.
    pub title: String,
    /// Status in words.
    pub status: &'static str,
    /// Badge class for the status.
    pub badge: &'static str,
    /// Model, duration and tool count, joined for display.
    pub summary: String,
    /// What it answered, if anything.
    pub preview: Option<String>,
    /// Why it failed, if it did.
    pub error: Option<String>,
    /// A steering message can be sent.
    pub can_steer: bool,
    /// It can be cancelled.
    pub can_cancel: bool,
    /// It can be removed from the list.
    pub can_delete: bool,
}

/// The rows to show, as a depth-first walk of the tree linked by `parent_id`.
///
/// Siblings list running entries first, then the rest in the order the agent started them (the input order). An entry
/// whose parent is unknown sits at the root, and so does an entry caught in a parent cycle.
#[must_use]
pub fn subagent_rows(infos: &[SubagentInfo]) -> Vec<SubagentRow> {
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (i, info) in infos.iter().enumerate() {
        index.entry(info.id.as_str()).or_insert(i);
    }
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (i, info) in infos.iter().enumerate() {
        let parent = info.parent_id.as_deref().and_then(|id| index.get(id).copied()).filter(|&p| p != i);
        children.entry(parent).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&i| (infos[i].status.is_finished(), i));
    }
    let mut rows = Vec::with_capacity(infos.len());
    let mut seen = HashSet::new();
    let roots = children.get(&None).cloned().unwrap_or_default();
    // Entries in a cycle have a known parent but are unreachable from any root: they become roots too.
    let stranded: Vec<usize> = (0..infos.len()).filter(|i| !roots.contains(i)).collect();
    for root in roots.into_iter().chain(stranded) {
        let mut stack = vec![(root, 0_usize)];
        while let Some((i, depth)) = stack.pop() {
            if !seen.insert(i) {
                continue;
            }
            rows.push(row_for(&infos[i], depth));
            if let Some(kids) = children.get(&Some(i)) {
                stack.extend(kids.iter().rev().map(|&kid| (kid, depth + 1)));
            }
        }
    }
    rows
}

fn row_for(info: &SubagentInfo, depth: usize) -> SubagentRow {
    let (status, badge) = match info.status {
        SubagentStatus::Running => ("running", "badge-accent"),
        SubagentStatus::Done => ("done", "badge-ok"),
        SubagentStatus::Error => ("failed", "badge-danger"),
        SubagentStatus::Cancelled => ("cancelled", "badge-muted"),
        SubagentStatus::Other => ("unknown", "badge-muted"),
    };
    let mut parts = Vec::new();
    parts.extend(info.model.clone());
    parts.extend(info.duration_ms.map(duration_label));
    parts.extend(info.tool_count.map(|n| format!("{n} tool calls")));
    parts.extend(info.last_tool.as_ref().map(|tool| format!("last: {tool}")));
    let running = info.status == SubagentStatus::Running;
    SubagentRow {
        id: info.id.clone(),
        depth,
        title: info.label.clone().filter(|l| !l.is_empty()).unwrap_or_else(|| info.name.clone()),
        status,
        badge,
        summary: parts.join(" · "),
        preview: info.answer_preview.clone().filter(|p| !p.is_empty()),
        error: info.error.clone().filter(|e| !e.is_empty()),
        can_steer: running && info.accepting_steer,
        can_cancel: running,
        can_delete: info.status.is_finished(),
    }
}

/// A duration in milliseconds as "850 ms", "4.2 s" or "3 m 5 s".
#[must_use]
pub fn duration_label(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{}.{} s", ms / 1000, (ms % 1000) / 100)
    } else {
        format!("{} m {} s", ms / 60_000, (ms % 60_000) / 1000)
    }
}

/// The steering text to send, or `None` when it is blank.
#[must_use]
pub fn steer_text(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn act(ctx: Ctx, subagent_id: String, action: SubagentAction) {
    if let Some(session_id) = open_id(ctx) {
        fire(ctx, routes::SUBAGENT_ACTION, &SubagentActionRequest { session_id, subagent_id, action });
    }
}

/// The sub-agent tree with a steering form for the row the user picked.
#[component]
pub fn SubagentsPanel(ctx: Ctx) -> impl IntoView {
    let rows = move || with_detail(ctx, |d| subagent_rows(&d.subagents)).unwrap_or_default();
    let target: RwSignal<Option<(String, String)>> = RwSignal::new(None);
    let text = RwSignal::new(String::new());
    let send = move || {
        if let (Some((id, _)), Some(body)) = (target.get_untracked(), steer_text(&text.get_untracked())) {
            act(ctx, id, SubagentAction::Steer { text: body });
            text.set(String::new());
            target.set(None);
        }
    };
    view! {
        <section class="prime-panel subagents" aria-label="Sub-agents">
            <h3>"Sub-agents"</h3>
            {move || (rows().is_empty()).then(|| view! { <p class="muted empty">"No sub-agents."</p> }.into_any())}
            <ul class="subagent-tree">
                {move || rows().into_iter().map(|row| subagent_row(ctx, row, target).into_any()).collect_view()}
            </ul>
            {move || (target.get().is_some()).then(|| view! { <form class="subagent-steer" on:submit=move |ev| { ev.prevent_default(); send(); }
                    on:keydown=move |ev: KeyboardEvent| if ev.key() == "Escape" { target.set(None); }>
                    <label for="subagent-steer-text">
                        {move || format!("Steer {}", target.get().map_or_else(String::new, |t| t.1))}
                    </label>
                    <input id="subagent-steer-text" type="text" autocomplete="off"
                        prop:value=move || text.get() on:input=move |ev| text.set(event_target_value(&ev)) />
                    <button type="submit" disabled=move || steer_text(&text.get()).is_none()>"Send"</button>
                    <button type="button" on:click=move |_| target.set(None)>"Cancel"</button>
                </form> }.into_any())}
        </section>
    }
}

fn subagent_row(ctx: Ctx, row: SubagentRow, target: RwSignal<Option<(String, String)>>) -> impl IntoView {
    let title = row.title.clone();
    let (steer_id, cancel_id, delete_id) = (row.id.clone(), row.id.clone(), row.id.clone());
    let steer_title = title.clone();
    let steer = row.can_steer.then(|| {
        view! {
            <button type="button" aria-label=format!("Steer {title}")
                on:click=move |_| target.set(Some((steer_id.clone(), steer_title.clone())))>"Steer"</button>
        }
    });
    let cancel = row.can_cancel.then(|| {
        view! {
            <button type="button" aria-label=format!("Cancel {}", row.title)
                on:click=move |_| act(ctx, cancel_id.clone(), SubagentAction::Cancel)>"Cancel"</button>
        }
    });
    let delete = row.can_delete.then(|| {
        view! {
            <button type="button" aria-label=format!("Remove {}", row.title)
                on:click=move |_| act(ctx, delete_id.clone(), SubagentAction::Delete)>"Remove"</button>
        }
    });
    view! {
        <li class="subagent" style=format!("margin-left: {}rem", row.depth)>
            <span class="subagent-title">{row.title.clone()}</span>
            <span class=format!("badge {}", row.badge)>{row.status}</span>
            <span class="muted">{row.summary.clone()}</span>
            {row.preview.map(|p| view! { <p class="subagent-preview">{p}</p> })}
            {row.error.map(|e| view! { <p class="field-error" role="alert">{e}</p> })}
            <span class="subagent-actions">{steer}{cancel}{delete}</span>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: &str, parent: Option<&str>, status: SubagentStatus) -> SubagentInfo {
        SubagentInfo {
            id: id.into(),
            parent_id: parent.map(Into::into),
            name: id.to_uppercase(),
            label: None,
            goal: None,
            status,
            model: None,
            duration_ms: None,
            tool_count: None,
            last_tool: None,
            answer_preview: None,
            error: None,
            accepting_steer: false,
            handle: None,
        }
    }

    fn ids(rows: &[SubagentRow]) -> Vec<(&str, usize)> {
        rows.iter().map(|r| (r.id.as_str(), r.depth)).collect()
    }

    #[test]
    fn nests_three_levels_and_puts_orphans_at_the_root() {
        let list = [
            info("c", Some("b"), SubagentStatus::Done),
            info("a", None, SubagentStatus::Done),
            info("b", Some("a"), SubagentStatus::Done),
            info("lost", Some("gone"), SubagentStatus::Done),
        ];
        let rows = subagent_rows(&list);
        // "c" started first, so its tree comes first only if its parents precede it; roots keep start order.
        assert_eq!(ids(&rows), [("a", 0), ("b", 1), ("c", 2), ("lost", 0)]);
    }

    #[test]
    fn running_entries_come_first_then_start_order() {
        let list = [
            info("done1", None, SubagentStatus::Done),
            info("run1", None, SubagentStatus::Running),
            info("done2", None, SubagentStatus::Error),
            info("run2", None, SubagentStatus::Running),
        ];
        let again = subagent_rows(&list);
        assert_eq!(ids(&again), [("run1", 0), ("run2", 0), ("done1", 0), ("done2", 0)]);
        // The same input always gives the same rows.
        assert_eq!(again, subagent_rows(&list));
    }

    #[test]
    fn a_parent_cycle_or_self_parent_does_not_loop_or_drop_rows() {
        let list = [
            info("x", Some("y"), SubagentStatus::Done),
            info("y", Some("x"), SubagentStatus::Done),
            info("z", Some("z"), SubagentStatus::Done),
        ];
        assert_eq!(subagent_rows(&list).len(), 3);
    }

    #[test]
    fn actions_follow_the_status() {
        let mut running = info("r", None, SubagentStatus::Running);
        running.accepting_steer = true;
        let done = info("d", None, SubagentStatus::Done);
        let rows = subagent_rows(&[running, done]);
        assert!(rows[0].can_steer && rows[0].can_cancel && !rows[0].can_delete);
        assert!(!rows[1].can_steer && !rows[1].can_cancel && rows[1].can_delete);
    }

    #[test]
    fn labels_durations_and_steer_text() {
        assert_eq!(duration_label(850), "850 ms");
        assert_eq!(duration_label(4200), "4.2 s");
        assert_eq!(duration_label(185_000), "3 m 5 s");
        assert_eq!(steer_text("  go left "), Some("go left".into()));
        assert_eq!(steer_text("   "), None);
        let mut labelled = info("l", None, SubagentStatus::Done);
        labelled.label = Some("Reviewer".into());
        assert_eq!(subagent_rows(&[labelled])[0].title, "Reviewer");
    }
}
